use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::query::{Changed, With, Without};
use bevy::ecs::system::{Commands, Query, Res};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    LifecycleProgress, NodComplianceState, NodConfirmedEvent, NodManualConfirmEvent,
};
use comply_dsp::{ChamberSfxEvent, ChamberSfxKind};
use comply_safety::SafetyConfig;

/// Marker for all UI entities belonging to the diegetic Physical Nod-to-Confirm prompt (`FEAT-35`).
#[derive(Component, Debug, Clone, Copy)]
pub struct NodPromptUiEntity;

#[derive(Component, Debug, Clone, Copy)]
pub struct NodPromptCardRoot;

#[derive(Component, Debug, Clone, Copy)]
pub struct NodPromptTitleText;

#[derive(Component, Debug, Clone, Copy)]
pub struct NodPromptProgressFill;

#[derive(Component, Debug, Clone, Copy)]
pub struct NodPromptManualButton;

/// Spawns the sleek, non-blocking diegetic Nod-to-Confirm prompt card below center view upon
/// entering `SessionState::ConditioningActive` (hidden unless a prompt or confirmation is active).
pub fn enter_nod_prompt_ui(
    mut commands: Commands,
    existing: Query<Entity, With<NodPromptUiEntity>>,
) {
    if !existing.is_empty() {
        return;
    }

    let root = commands
        .spawn((
            NodPromptUiEntity,
            NodPromptCardRoot,
            GlobalZIndex(50),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                bottom: Val::Px(112.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            Visibility::Hidden,
        ))
        .id();

    let card = commands
        .spawn((
            NodPromptUiEntity,
            ChildOf(root),
            Node {
                width: Val::Px(370.0),
                padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                row_gap: Val::Px(7.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.13, 0.88)),
            BorderColor::all(Color::srgba(0.28, 0.78, 0.94, 0.85)),
        ))
        .id();

    commands.spawn((
        NodPromptUiEntity,
        NodPromptTitleText,
        ChildOf(card),
        Text::new("NOD TO CONFIRM YOU ARE LISTENING"),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(Color::srgb(0.86, 0.96, 1.0)),
    ));

    // Live pitch-deflection progress bar (`0% -> 100%` as you nod downward).
    let track = commands
        .spawn((
            NodPromptUiEntity,
            ChildOf(card),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(6.0),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.12, 0.18, 0.26, 0.85)),
        ))
        .id();

    commands.spawn((
        NodPromptUiEntity,
        NodPromptProgressFill,
        ChildOf(track),
        Node {
            width: Val::Percent(0.0),
            height: Val::Percent(100.0),
            ..Default::default()
        },
        BackgroundColor(Color::srgb(0.24, 0.88, 0.92)),
    ));

    // Ergonomic desktop / SBS / VR laser fallback button (`[N]`).
    let btn = commands
        .spawn((
            NodPromptUiEntity,
            NodPromptManualButton,
            Button,
            ChildOf(card),
            Node {
                padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.16, 0.34, 0.44)),
        ))
        .id();

    commands.spawn((
        NodPromptUiEntity,
        ChildOf(btn),
        Text::new("Nod / Confirm [N]"),
        TextFont {
            font_size: FontSize::Px(11.5),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
}

/// Updates the floating Nod-to-Confirm prompt card, live pitch-deflection progress bar,
/// `[N]` / button fallback triggers, and `ComplianceChime` SFX forwarding (`FEAT-35`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_nod_prompt_ui(
    safety: Res<SafetyConfig>,
    lifecycle: Option<Res<LifecycleProgress>>,
    nod: Option<Res<NodComplianceState>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut confirmed_events: Option<MessageReader<NodConfirmedEvent>>,
    mut manual_writer: Option<MessageWriter<NodManualConfirmEvent>>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
    mut roots: Query<&mut Visibility, (With<NodPromptCardRoot>, Without<NodPromptManualButton>)>,
    mut titles: Query<(&mut Text, &mut TextColor), With<NodPromptTitleText>>,
    mut fills: Query<
        (&mut Node, &mut BackgroundColor),
        (With<NodPromptProgressFill>, Without<NodPromptManualButton>),
    >,
    mut manual_buttons: Query<
        (&Interaction, &mut Visibility, &mut BackgroundColor),
        (
            With<NodPromptManualButton>,
            Without<NodPromptCardRoot>,
            Without<NodPromptProgressFill>,
        ),
    >,
    changed_buttons: Query<&Interaction, (Changed<Interaction>, With<NodPromptManualButton>)>,
) {
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let can_show = !safety.emergency_triggered && lum >= comply_director::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if let Some(reader) = confirmed_events.as_mut() {
        for _ in reader.read() {
            if can_show
                && let Some(writer) = sfx_writer.as_mut()
            {
                writer.write(ChamberSfxEvent::new(ChamberSfxKind::ComplianceChime));
            }
        }
    }

    let Some(state) = nod.as_deref().filter(|n| n.active && can_show) else {
        for mut vis in &mut roots {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    let showing_prompt = state.prompt_visible;
    let showing_confirm = !showing_prompt && state.confirmation_timer > 0.0;
    let visible = showing_prompt || showing_confirm;

    for mut vis in &mut roots {
        let desired = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }
    if !visible {
        return;
    }

    // Handle desktop `[N]` key or clicking the diegetic `[ Nod / Confirm [N] ]` pill.
    if showing_prompt {
        let mut trigger = keys.as_deref().is_some_and(|k| k.just_pressed(KeyCode::KeyN));
        for interaction in &changed_buttons {
            if *interaction == Interaction::Pressed {
                trigger = true;
            }
        }
        if trigger
            && let Some(writer) = manual_writer.as_mut()
        {
            writer.write(NodManualConfirmEvent);
        }
    }

    for (interaction, mut vis, mut bg) in &mut manual_buttons {
        let desired = if showing_prompt {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
        let target_bg = match *interaction {
            Interaction::Pressed => Color::srgb(0.24, 0.56, 0.70),
            Interaction::Hovered => Color::srgb(0.22, 0.46, 0.58),
            Interaction::None => Color::srgb(0.16, 0.34, 0.44),
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
    }

    let (title_str, title_color, fill_pct, fill_color) = if showing_confirm {
        (
            state.confirmation_text.as_str(),
            Color::srgb(0.48, 0.98, 0.78),
            100.0,
            Color::srgb(0.32, 0.94, 0.70),
        )
    } else {
        (
            state.prompt_text.as_str(),
            Color::srgb(0.86, 0.96, 1.0),
            (state.nod_progress.clamp(0.0, 1.0) * 100.0).clamp(0.0, 100.0),
            Color::srgb(0.24, 0.88, 0.92),
        )
    };

    for (mut text, mut color) in &mut titles {
        if text.0 != title_str {
            text.0 = title_str.to_string();
        }
        color.0 = title_color;
    }
    for (mut node, mut bg) in &mut fills {
        node.width = Val::Percent(fill_pct);
        bg.0 = fill_color;
    }
}

/// Despawns the diegetic Nod-to-Confirm prompt card upon exiting `SessionState::ConditioningActive`.
pub fn exit_nod_prompt_ui(
    mut commands: Commands,
    entities: Query<Entity, With<NodPromptUiEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::message::Messages;

    #[test]
    fn nod_prompt_ui_displays_progress_triggers_manual_key_and_emits_chime() {
        let mut app = App::new();
        app.init_resource::<SafetyConfig>()
            .init_resource::<LifecycleProgress>()
            .init_resource::<NodComplianceState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<NodConfirmedEvent>()
            .add_message::<NodManualConfirmEvent>()
            .add_message::<ChamberSfxEvent>()
            .add_systems(Update, (enter_nod_prompt_ui, update_nod_prompt_ui));

        // Hidden while inactive.
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<NodPromptCardRoot>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Hidden
        );

        // Activate prompt -> card becomes visible, pressing [N] emits NodManualConfirmEvent!
        {
            let mut n = app.world_mut().resource_mut::<NodComplianceState>();
            n.active = true;
            n.prompt_visible = true;
            n.nod_progress = 0.65;
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyN);
        app.world_mut().write_message(NodConfirmedEvent {
            prompt_index: 1,
            source: comply_director::NodConfirmSource::DesktopFallback,
        });
        app.update();

        assert_eq!(
            app.world_mut()
                .query_filtered::<&Visibility, With<NodPromptCardRoot>>()
                .single(app.world())
                .copied()
                .unwrap(),
            Visibility::Inherited
        );
        assert!(
            !app.world()
                .resource::<Messages<NodManualConfirmEvent>>()
                .is_empty(),
            "Pressing [N] during active nod prompt must emit NodManualConfirmEvent"
        );
        assert!(
            !app.world()
                .resource::<Messages<ChamberSfxEvent>>()
                .is_empty(),
            "NodConfirmedEvent must emit ChamberSfxKind::ComplianceChime"
        );
    }
}
