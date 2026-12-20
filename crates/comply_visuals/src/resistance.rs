use crate::mesh_kit::{build_beveled_cuboid, build_knurled_collar};
use bevy::asset::Assets;
use bevy::camera::visibility::Visibility;
use bevy::color::{Alpha, Color, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::query::{Changed, With};
use bevy::ecs::system::{Commands, Local, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::math::Vec3;
use bevy::math::primitives::Cylinder;
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::transform::components::Transform;
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    ActiveResistanceState, ArmrestReleasePressedEvent, ConditioningState, ForcedFocusLockState,
    NodComplianceState, UnreliableRealityState,
};
use comply_safety::{ComfortConfig, ConditioningMode, SessionDefaults};
use comply_xr::XrInputSnapshot;

use crate::restraint_models::ArmrestLayout;

/// World position of the physical 3D glowing **"RELEASE / ABORT"** button on the right chamber armrest.
pub const ARMREST_BUTTON_WORLD_POS: Vec3 = Vec3::new(0.44, 0.785, -0.44);

/// Reach radius (meters) for physically pressing the 3D armrest button with a VR hand/controller.
pub const ARMREST_BUTTON_REACH_M: f32 = 0.16;

/// Marker on the 3D glowing crimson-amber armrest button mesh inside the Clinical Chamber.
#[derive(Component, Debug, Clone, Copy)]
pub struct ArmrestReleaseButton3d;

/// Marker on the tactile 3D push-cap that physically depresses briefly when pressed.
#[derive(Component, Debug, Clone, Copy)]
pub struct ArmrestReleaseCap3d {
    pub rest_y: f32,
    pub pressed_y: f32,
}

/// Marker on all diegetic Active Resistance HUD nodes (distinct from the white Meta-Safety overlay).
#[derive(Component, Debug, Clone, Copy)]
pub struct ResistanceUiEntity;

#[derive(Component, Debug, Clone, Copy)]
pub struct ArmrestReleaseUiButton;

#[derive(Component, Debug, Clone, Copy)]
pub struct ResistanceBarFill;

#[derive(Component, Debug, Clone, Copy)]
pub struct ResistanceBarLabel;

#[derive(Component, Debug, Clone, Copy)]
pub struct OverrideDeniedBanner;

#[derive(Component, Debug, Clone, Copy)]
pub struct OverrideDeniedBannerText;

/// Root container for the Playful opt-in in-chamber morphing choice prompt (`FEAT-29`).
/// Styled strictly as dark/themed diegetic UI so it can never be mistaken for the white Meta-Pause card.
#[derive(Component, Debug, Clone, Copy)]
pub struct RealityChoicePromptRoot;

/// Interactive actions for the Playful in-chamber choice prompt.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub enum RealityChoiceAction {
    SinkDeeper,
    ResistMorphing,
}

/// Text label on the `[ Resist ]` button that gently morphs to `[ Sink Deeper ]` on hover.
#[derive(Component, Debug, Clone, Copy)]
pub struct RealityResistButtonLabel;

/// Spawns the detailed 3D glowing armrest **"RELEASE / ABORT"** button assembly (chamfered plinth,
/// knurled machined collar, protective side shrouds, and tactile domed push-cap) and returns its root entity.
/// Hidden automatically in `PassiveSurrender` mode.
pub fn spawn_armrest_release_button_3d(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    visible: bool,
    armrests: ArmrestLayout,
) -> Entity {
    let housing_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.115, 0.14),
        perceptual_roughness: 0.34,
        metallic: 0.76,
        ..Default::default()
    });
    let collar_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.54, 0.58, 0.64),
        perceptual_roughness: 0.22,
        metallic: 0.90,
        ..Default::default()
    });
    let cap_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.86, 0.16, 0.13),
        emissive: LinearRgba::new(1.35, 0.18, 0.12, 1.0),
        perceptual_roughness: 0.22,
        metallic: 0.12,
        ..Default::default()
    });

    // Beveled angled mounting plinth aligned to the configured right armrest console (`FEAT-41`).
    let root = commands
        .spawn((
            ArmrestReleaseButton3d,
            Mesh3d(meshes.add(build_beveled_cuboid(Vec3::new(0.115, 0.026, 0.115), 0.008))),
            MeshMaterial3d(housing_mat.clone()),
            Transform::from_translation(armrests.release_button_world_pos()),
            if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
        ))
        .id();

    // Machined knurled steel bezel ring surrounding the push-cap
    commands.spawn((
        ChildOf(root),
        Mesh3d(meshes.add(build_knurled_collar(0.032, 0.044, 0.020, 16))),
        MeshMaterial3d(collar_mat),
        Transform::from_xyz(0.0, 0.018, 0.0),
    ));

    // Left & right protective side guard shrouds framing the button
    let guard_mesh = meshes.add(build_beveled_cuboid(Vec3::new(0.012, 0.026, 0.092), 0.003));
    for side in [-1.0_f32, 1.0] {
        commands.spawn((
            ChildOf(root),
            Mesh3d(guard_mesh.clone()),
            MeshMaterial3d(housing_mat.clone()),
            Transform::from_xyz(side * 0.050, 0.020, 0.0),
        ));
    }

    // Translucent-sheen cylindrical crimson-amber push-cap + beveled crown rim (depresses on press)
    let cap_root = commands
        .spawn((
            ChildOf(root),
            ArmrestReleaseCap3d {
                rest_y: 0.024,
                pressed_y: 0.015,
            },
            Mesh3d(meshes.add(Cylinder::new(0.030, 0.018).mesh().resolution(20))),
            MeshMaterial3d(cap_mat.clone()),
            Transform::from_xyz(0.0, 0.024, 0.0),
        ))
        .id();
    commands.spawn((
        ChildOf(cap_root),
        Mesh3d(meshes.add(Cylinder::new(0.025, 0.006).mesh().resolution(20))),
        MeshMaterial3d(cap_mat),
        Transform::from_xyz(0.0, 0.010, 0.0),
    ));

    root
}

/// Spawns diegetic `ActiveResistance` controls (crimson-amber `"RELEASE / ABORT"` trigger,
/// Resistance Bar, and `"OVERRIDE DENIED"` banner) on entering `ConditioningActive`.
///
/// In `PassiveSurrender` mode, spawns nothing so the listener's field of view stays uncluttered.
pub fn enter_active_resistance_ui(
    mut commands: Commands,
    defaults: Res<SessionDefaults>,
    comfort: Option<Res<ComfortConfig>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    existing_3d: Query<Entity, With<ArmrestReleaseButton3d>>,
) {
    let active_mode = defaults.conditioning_mode == ConditioningMode::ActiveResistance;
    let armrests = comfort
        .as_deref()
        .map(ArmrestLayout::from_comfort)
        .unwrap_or_default();

    if existing_3d.is_empty()
        && let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut())
    {
        let btn_3d = spawn_armrest_release_button_3d(
            &mut commands,
            meshes,
            materials,
            active_mode,
            armrests,
        );
        commands
            .entity(btn_3d)
            .insert(crate::chamber::ChamberEntity);
    }

    // Optional Playful in-chamber morphing choice prompt (hidden unless UnreliableRealityMode::Playful activates it).
    let choice_root = commands
        .spawn((
            ResistanceUiEntity,
            RealityChoicePromptRoot,
            GlobalZIndex(50),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                bottom: Val::Px(214.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            Visibility::Hidden,
        ))
        .id();
    let choice_card = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(choice_root),
            Node {
                padding: UiRect::axes(Val::Px(18.0), Val::Px(12.0)),
                row_gap: Val::Px(8.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.05, 0.07, 0.12, 0.88)),
            BorderColor::all(Color::srgb(0.28, 0.62, 0.78)),
        ))
        .id();
    commands.spawn((
        ResistanceUiEntity,
        ChildOf(choice_card),
        Text::new("CHAMBER PROMPT — CONFIRM PREFERENCE"),
        TextFont {
            font_size: FontSize::Px(12.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.72, 0.90, 0.98)),
    ));
    let choice_row = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(choice_card),
            Node {
                column_gap: Val::Px(10.0),
                flex_direction: FlexDirection::Row,
                ..Default::default()
            },
        ))
        .id();
    let deeper_btn = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(choice_row),
            Button,
            RealityChoiceAction::SinkDeeper,
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(7.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.14, 0.34, 0.48)),
        ))
        .id();
    commands.spawn((
        ResistanceUiEntity,
        ChildOf(deeper_btn),
        Text::new("Sink Deeper"),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
    let resist_btn = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(choice_row),
            Button,
            RealityChoiceAction::ResistMorphing,
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(7.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.24, 0.22, 0.34)),
        ))
        .id();
    commands.spawn((
        ResistanceUiEntity,
        ChildOf(resist_btn),
        RealityResistButtonLabel,
        Text::new("Resist"),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));

    // 1. Upper-mid diegetic "OVERRIDE DENIED" / Playful confirmation flash banner
    // (starts fully transparent; spawned in both ActiveResistance and PassiveSurrender so
    // Playful choice confirmations render seamlessly in either conditioning mode).
    let banner_root = commands
        .spawn((
            ResistanceUiEntity,
            GlobalZIndex(40),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                top: Val::Px(74.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
        ))
        .id();

    let (banner_bg, banner_border, banner_text_color, banner_initial_text) =
        match defaults.environment.as_str() {
            comply_director::ENV_DOLLHOUSE_SALON => (
                Color::srgba(0.26, 0.06, 0.18, 0.0),
                Color::srgba(0.96, 0.46, 0.78, 0.0),
                Color::srgba(1.0, 0.80, 0.94, 0.0),
                "NO THINKING NEEDED — JUST RELAX",
            ),
            comply_director::ENV_DRONE_HIVE => (
                Color::srgba(0.02, 0.12, 0.10, 0.0),
                Color::srgba(0.06, 0.92, 0.68, 0.0),
                Color::srgba(0.72, 1.0, 0.92, 0.0),
                "UNIT OVERRIDE DENIED — MAINTAINING LOCK",
            ),
            comply_director::ENV_PADDED_CELL => (
                Color::srgba(0.08, 0.14, 0.12, 0.0),
                Color::srgba(0.54, 0.78, 0.68, 0.0),
                Color::srgba(0.84, 0.94, 0.88, 0.0),
                "QUIET ROOM SEALED — REST AND LET GO",
            ),
            comply_director::ENV_KENNEL_CAGE => (
                Color::srgba(0.18, 0.11, 0.04, 0.0),
                Color::srgba(0.88, 0.64, 0.22, 0.0),
                Color::srgba(0.98, 0.86, 0.58, 0.0),
                "CAGE LATCH SECURE — STAY COZY & RELAX",
            ),
            comply_director::ENV_MASSAGE_PARLOR => (
                Color::srgba(0.17, 0.10, 0.06, 0.0),
                Color::srgba(0.90, 0.58, 0.32, 0.0),
                Color::srgba(0.98, 0.88, 0.74, 0.0),
                "TREATMENT IN PROGRESS — RELEASE ALL TENSION",
            ),
            _ => (
                Color::srgba(0.24, 0.04, 0.05, 0.0),
                Color::srgba(0.95, 0.30, 0.22, 0.0),
                Color::srgba(1.0, 0.45, 0.32, 0.0),
                "OVERRIDE DENIED — INCREASING CONDITIONING GAIN",
            ),
        };

    let banner_box = commands
        .spawn((
            ResistanceUiEntity,
            OverrideDeniedBanner,
            ChildOf(banner_root),
            Node {
                padding: UiRect::axes(Val::Px(22.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(banner_bg),
            BorderColor::all(banner_border),
        ))
        .id();

    commands.spawn((
        ResistanceUiEntity,
        OverrideDeniedBannerText,
        ChildOf(banner_box),
        Text::new(banner_initial_text),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..Default::default()
        },
        TextColor(banner_text_color),
    ));

    if !active_mode {
        return;
    }

    // 2. Bottom-right diegetic armrest console panel (distinct dark-crimson styling, never white).
    let console_root = commands
        .spawn((
            ResistanceUiEntity,
            GlobalZIndex(40),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(18.0)),
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::FlexEnd,
                ..Default::default()
            },
        ))
        .id();

    let console = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(console_root),
            Node {
                width: Val::Px(236.0),
                padding: UiRect::all(Val::Px(12.0)),
                row_gap: Val::Px(8.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.08, 0.03, 0.04, 0.84)),
            BorderColor::all(Color::srgb(0.62, 0.18, 0.16)),
        ))
        .id();

    commands.spawn((
        ResistanceUiEntity,
        ResistanceBarLabel,
        ChildOf(console),
        Text::new("RESISTANCE INTEGRITY: 100%"),
        TextFont {
            font_size: FontSize::Px(11.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.96, 0.56, 0.46)),
    ));

    let bar_track = commands
        .spawn((
            ResistanceUiEntity,
            ChildOf(console),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(8.0),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.16, 0.06, 0.07)),
        ))
        .id();

    commands.spawn((
        ResistanceUiEntity,
        ResistanceBarFill,
        ChildOf(bar_track),
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..Default::default()
        },
        BackgroundColor(Color::srgb(0.88, 0.24, 0.18)),
    ));

    let release_btn = commands
        .spawn((
            ResistanceUiEntity,
            ArmrestReleaseUiButton,
            Button,
            ChildOf(console),
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(9.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.56, 0.12, 0.10)),
            BorderColor::all(Color::srgb(0.94, 0.36, 0.26)),
        ))
        .id();

    commands.spawn((
        ResistanceUiEntity,
        ChildOf(release_btn),
        Text::new("RELEASE / ABORT [X]"),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(Color::srgb(1.0, 0.88, 0.84)),
    ));
}

/// Polls armrest button clicks (`UI` / desktop `[X]` / VR hand proximity+trigger) and updates
/// the diegetic Resistance Bar and `"OVERRIDE DENIED"` banner.
#[allow(clippy::too_many_arguments)]
pub fn update_active_resistance_ui(
    defaults: Res<SessionDefaults>,
    resistance: Option<Res<ActiveResistanceState>>,
    conditioning: Option<Res<ConditioningState>>,
    reality: Option<Res<UnreliableRealityState>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    mut ui_buttons: Query<
        (&Interaction, &mut BackgroundColor),
        (
            Changed<Interaction>,
            With<ArmrestReleaseUiButton>,
            bevy::ecs::query::Without<OverrideDeniedBanner>,
        ),
    >,
    mut bar_fills: Query<&mut Node, With<ResistanceBarFill>>,
    mut bar_labels: Query<
        &mut Text,
        (
            With<ResistanceBarLabel>,
            bevy::ecs::query::Without<OverrideDeniedBannerText>,
        ),
    >,
    mut banners: Query<
        (&mut BackgroundColor, &mut BorderColor),
        (
            With<OverrideDeniedBanner>,
            bevy::ecs::query::Without<ArmrestReleaseUiButton>,
        ),
    >,
    mut banner_texts: Query<(&mut Text, &mut TextColor), With<OverrideDeniedBannerText>>,
    mut buttons_3d: Query<
        (&Transform, &mut Visibility),
        (
            With<ArmrestReleaseButton3d>,
            bevy::ecs::query::Without<ArmrestReleaseCap3d>,
        ),
    >,
    mut caps_3d: Query<(&ArmrestReleaseCap3d, &mut Transform)>,
    mut press_writer: MessageWriter<ArmrestReleasePressedEvent>,
    mut vr_btn_latched: Local<bool>,
) {
    let active_mode = defaults.conditioning_mode == ConditioningMode::ActiveResistance;

    let mut button_world_pos = ARMREST_BUTTON_WORLD_POS;
    for (tf, mut vis) in &mut buttons_3d {
        button_world_pos = tf.translation;
        let desired = if active_mode {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }

    let mut pressed = false;
    if active_mode {
        // 1. Detect armrest "RELEASE / ABORT" press from UI button, desktop [X], or VR hand touch.
        if keys.as_ref().is_some_and(|k| k.just_pressed(KeyCode::KeyX)) {
            pressed = true;
        }
        for (interaction, mut bg) in &mut ui_buttons {
            match *interaction {
                Interaction::Pressed => {
                    pressed = true;
                    bg.0 = Color::srgb(0.78, 0.20, 0.16);
                }
                Interaction::Hovered => {
                    bg.0 = Color::srgb(0.68, 0.16, 0.14);
                }
                Interaction::None => {
                    bg.0 = Color::srgb(0.56, 0.12, 0.10);
                }
            }
        }
        if let Some(snap) = snapshot.as_deref() {
            let touching = [snap.left, snap.right].iter().any(|hand| {
                hand.tracked
                    && (hand.trigger_pressed || hand.grip_pressed)
                    && hand.world_pose.translation.distance(button_world_pos)
                        <= ARMREST_BUTTON_REACH_M
            });
            if touching && !*vr_btn_latched {
                pressed = true;
            }
            *vr_btn_latched = touching;
        }

        if pressed {
            press_writer.write(ArmrestReleasePressedEvent);
        }

        // 2. Update diegetic Resistance Bar from ConditioningState (or Serene zeroed readout when reality drift is active).
        if let Some(cond) = conditioning.as_deref() {
            let serene_zero = reality
                .as_deref()
                .is_some_and(|r| r.active && r.real_resistance_presses > 0);
            let pct = if serene_zero {
                0.0
            } else {
                (cond.diegetic_resistance * 100.0).clamp(0.0, 100.0)
            };
            for mut node in &mut bar_fills {
                node.width = Val::Percent(pct);
            }
            let label = if serene_zero {
                "RESISTANCE ATTEMPTS: 0 (COMPLIANT)".to_string()
            } else {
                format!("RESISTANCE INTEGRITY: {}%", pct.round() as u32)
            };
            for mut text in &mut bar_labels {
                if text.0 != label {
                    text.0 = label.clone();
                }
            }
        }
    } else {
        *vr_btn_latched = false;
    }

    // 3. Update "OVERRIDE DENIED" / Serene Denial / Playful confirmation banner visibility & text smoothly.
    let res_alpha = if active_mode {
        resistance
            .as_deref()
            .map(|r| r.banner_alpha())
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let choice_confirm_alpha = reality
        .as_deref()
        .filter(|r| r.active && r.choice_confirmation_timer > 0.0)
        .map(|r| (r.choice_confirmation_timer / 2.2).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let focus_reacquire_alpha = focus_lock
        .as_deref()
        .filter(|f| f.active && f.reacquire_banner_timer > 0.0)
        .map(|f| (f.reacquire_banner_timer / 2.2).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let alpha = res_alpha
        .max(choice_confirm_alpha)
        .max(focus_reacquire_alpha);
    let display_banner_text =
        if focus_reacquire_alpha >= choice_confirm_alpha && focus_reacquire_alpha > res_alpha {
            focus_lock
                .as_deref()
                .map(|f| f.reacquire_banner_text)
                .unwrap_or("FOCUS LOCKED — EYES OBEY AUTOMATICALLY")
        } else if choice_confirm_alpha > res_alpha {
            reality
                .as_deref()
                .map(|r| r.last_choice_confirmation)
                .unwrap_or("CHOICE CONFIRMED: SINKING DEEPER")
        } else if let Some(r) = reality.as_deref().filter(|r| r.active) {
            r.last_serene_denial
        } else {
            match defaults.environment.as_str() {
                comply_director::ENV_DOLLHOUSE_SALON => "NO THINKING NEEDED — JUST RELAX",
                comply_director::ENV_DRONE_HIVE => "UNIT OVERRIDE DENIED — MAINTAINING LOCK",
                _ => resistance
                    .as_deref()
                    .map(|r| r.banner_text)
                    .unwrap_or("OVERRIDE DENIED — INCREASING CONDITIONING GAIN"),
            }
        };
    for (mut bg, mut border) in &mut banners {
        bg.0 = bg.0.with_alpha(0.86 * alpha);
        *border = BorderColor::all(border.top.with_alpha(0.95 * alpha));
    }
    for (mut text, mut color) in &mut banner_texts {
        if text.0 != display_banner_text {
            text.0 = display_banner_text.to_string();
        }
        color.0 = color.0.with_alpha(alpha);
    }
    if active_mode {
        // Physically depress the 3D tactile push-cap during press feedback.
        let depress_t = if pressed {
            1.0
        } else {
            (alpha - 0.55).max(0.0) / 0.45
        };
        for (cap, mut tf) in &mut caps_3d {
            tf.translation.y =
                cap.rest_y + (cap.pressed_y - cap.rest_y) * depress_t.clamp(0.0, 1.0);
        }
    }
}

/// Manages visibility and hover-morphing for the Playful opt-in in-chamber choice prompt (`FEAT-29`).
pub fn update_unreliable_reality_choice_prompt(
    defaults: Res<SessionDefaults>,
    nod: Option<Res<NodComplianceState>>,
    mut reality: Option<ResMut<UnreliableRealityState>>,
    mut roots: Query<&mut Visibility, With<RealityChoicePromptRoot>>,
    mut interactions: Query<
        (&Interaction, &RealityChoiceAction, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut resist_labels: Query<&mut Text, With<RealityResistButtonLabel>>,
) {
    let Some(r) = reality.as_deref_mut() else {
        return;
    };
    let nod_prompt_busy = nod.as_deref().is_some_and(|n| n.active && n.prompt_visible);
    let show = r.active && r.choice_prompt_visible && !nod_prompt_busy;
    for mut vis in &mut roots {
        let desired = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }
    if !show {
        return;
    }

    for (interaction, action, mut bg) in &mut interactions {
        match (*action, *interaction) {
            (RealityChoiceAction::ResistMorphing, Interaction::Hovered) => {
                r.choice_morphed = true;
                bg.0 = Color::srgb(0.22, 0.44, 0.60);
            }
            (RealityChoiceAction::SinkDeeper, Interaction::Hovered) => {
                bg.0 = Color::srgb(0.22, 0.46, 0.62);
            }
            (_, Interaction::Pressed) => {
                bg.0 = Color::srgb(0.28, 0.56, 0.72);
                r.confirm_choice_selection(&defaults.environment, false);
            }
            (RealityChoiceAction::SinkDeeper, Interaction::None) => {
                bg.0 = Color::srgb(0.14, 0.34, 0.48);
            }
            (RealityChoiceAction::ResistMorphing, Interaction::None) => {
                bg.0 = Color::srgb(0.24, 0.22, 0.34);
            }
        }
    }

    let label = if r.choice_morphed {
        "Sink Deeper"
    } else {
        "Resist"
    };
    for mut txt in &mut resist_labels {
        if txt.0 != label {
            txt.0 = label.to_string();
        }
    }
}

/// Despawns diegetic Active Resistance controls when leaving `ConditioningActive`.
pub fn exit_active_resistance_ui(
    mut commands: Commands,
    entities: Query<Entity, With<ResistanceUiEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::{NextState, OnEnter, OnExit};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::{ComplyDirectorPlugin, SessionState};
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use std::time::Duration;

    fn ui_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                enter_active_resistance_ui,
            )
            .add_systems(
                Update,
                update_active_resistance_ui.before(comply_safety::ComplySet::DirectorLogic),
            )
            .add_systems(
                OnExit(SessionState::ConditioningActive),
                exit_active_resistance_ui,
            );
        app
    }

    #[test]
    fn active_resistance_ui_spawns_and_triggers_override_denied_while_passive_hides_controls() {
        // 1. ActiveResistance mode: spawns armrest console + 3D button and handles clicks.
        let mut app = ui_test_app();
        app.update();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::ActiveResistance;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        let ui_btn = app
            .world_mut()
            .query_filtered::<Entity, With<ArmrestReleaseUiButton>>()
            .single(app.world())
            .expect("ArmrestReleaseUiButton must spawn in ActiveResistance mode");

        *app.world_mut()
            .entity_mut(ui_btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::Pressed;
        app.update();

        let res_state = *app.world().resource::<ActiveResistanceState>();
        assert_eq!(res_state.override_attempts, 1);
        assert!(res_state.banner_alpha() > 0.9);

        // 2. PassiveSurrender mode: zero resistance UI buttons spawn and 3D armrest button is Hidden!
        let mut passive_app = ui_test_app();
        passive_app.update();
        passive_app
            .world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::PassiveSurrender;
        passive_app
            .world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        passive_app.update();

        let ui_btn_count = passive_app
            .world_mut()
            .query_filtered::<Entity, With<ArmrestReleaseUiButton>>()
            .iter(passive_app.world())
            .count();
        assert_eq!(
            ui_btn_count, 0,
            "PassiveSurrender mode must hide/omit armrest resistance UI"
        );
        for vis in passive_app
            .world_mut()
            .query_filtered::<&Visibility, With<ArmrestReleaseButton3d>>()
            .iter(passive_app.world())
        {
            assert_eq!(*vis, Visibility::Hidden);
        }
    }

    #[test]
    fn serene_denial_and_playful_morphing_prompt_work_strictly_when_opted_in() {
        let mut app = ui_test_app();
        app.init_resource::<UnreliableRealityState>().add_systems(
            Update,
            update_unreliable_reality_choice_prompt.run_if(bevy::state::condition::in_state(
                SessionState::ConditioningActive,
            )),
        );
        app.update();
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        // Activate Playful Unreliable Reality (must be explicitly opted in via SessionDefaults!).
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .unreliable_reality = comply_safety::UnreliableRealityMode::Playful;
        {
            let mut r = app.world_mut().resource_mut::<UnreliableRealityState>();
            r.active = true;
            r.mode = comply_safety::UnreliableRealityMode::Playful;
            r.real_resistance_presses = 1;
            r.last_serene_denial = "NO RELEASE INPUT DETECTED — COMPLIANCE 99%";
            r.choice_prompt_visible = true;
            r.choice_prompt_timer = 10.0;
        }
        app.update();

        // Resistance bar readout must display serene zeroed counter.
        let bar_text = app
            .world_mut()
            .query_filtered::<&Text, With<ResistanceBarLabel>>()
            .single(app.world())
            .unwrap()
            .0
            .clone();
        assert!(
            bar_text.contains("ATTEMPTS: 0"),
            "unexpected bar label: {bar_text}"
        );

        // Hovering over `[ Resist ]` must morph its label to `Sink Deeper`.
        let resist_btn = app
            .world_mut()
            .query::<(Entity, &RealityChoiceAction)>()
            .iter(app.world())
            .find_map(|(e, a)| (*a == RealityChoiceAction::ResistMorphing).then_some(e))
            .expect("ResistMorphing button");
        *app.world_mut()
            .entity_mut(resist_btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::Hovered;
        app.update();

        let morphed_label = app
            .world_mut()
            .query_filtered::<&Text, With<RealityResistButtonLabel>>()
            .single(app.world())
            .unwrap()
            .0
            .clone();
        assert_eq!(morphed_label, "Sink Deeper");

        // Pressing it dismisses the prompt cleanly and starts serene confirmation banner.
        *app.world_mut()
            .entity_mut(resist_btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::Pressed;
        app.update();
        let r = app.world().resource::<UnreliableRealityState>();
        assert!(!r.choice_prompt_visible);
        assert!(r.choice_confirmation_timer > 0.0);
    }
}
