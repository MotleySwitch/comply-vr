use bevy::color::Color;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
use bevy::ui::{BackgroundColor, BorderColor, FlexDirection, Node, UiRect, Val};
use comply_director::BUILTIN_ENVIRONMENTS;

use crate::reception::types::{
    IntakeButtonAction, IntakeButtonBaseColor, IntakeLabel, IntakeLobbyEntity,
};
use crate::reception::layout::{
    KIOSK_ACCENT_TEAL, KIOSK_FIELD_BG, KIOSK_INK_MUTED, KIOSK_INK_PRIMARY, KIOSK_RULE_BORDER,
    spawn_kiosk_action_button, spawn_kiosk_button_tagged, spawn_kiosk_card, spawn_kiosk_field_row,
    spawn_kiosk_heading,
};
use crate::reception::room::reception_chamber_transom_color;
use crate::reception::state::ReceptionChamberCard;

/// Step 3: 3x3 Visual Chamber Assignment Grid (live-tints Reception corridor transom) + Atmosphere & Pacing.
pub fn spawn_step_chamber(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 3 OF 6 // CHAMBER ASSIGNMENT & ATMOSPHERE",
        "Select a conditioning chamber below — notice the corridor door transom behind the reception desk tint to match.",
    );

    // 1. 3x3 Visual Chamber Picker Grid covering all 9 built-in environments.
    let grid_card = spawn_kiosk_card(commands, parent, "ASSIGNED CONDITIONING CHAMBER");
    for row_envs in BUILTIN_ENVIRONMENTS.chunks(3).enumerate() {
        let (row_idx, chunk) = row_envs;
        let row = commands
            .spawn((
                IntakeLobbyEntity,
                ChildOf(grid_card),
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(8.0),
                    ..Default::default()
                },
            ))
            .id();
        for (col_idx, env) in chunk.iter().enumerate() {
            let env_idx = row_idx * 3 + col_idx;
            let (swatch_color, _) = reception_chamber_transom_color(env.id);
            let card_bg = if env_idx == 0 {
                Color::srgb(0.863, 0.933, 0.929)
            } else {
                KIOSK_FIELD_BG
            };
            let card_border = if env_idx == 0 {
                KIOSK_ACCENT_TEAL
            } else {
                KIOSK_RULE_BORDER
            };
            let card = commands
                .spawn((
                    IntakeLobbyEntity,
                    ReceptionChamberCard(env_idx),
                    ChildOf(row),
                    Button,
                    IntakeButtonAction::SelectEnvironment(env_idx),
                    IntakeButtonBaseColor(card_bg),
                    Node {
                        width: Val::Percent(33.33),
                        min_height: Val::Px(54.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(4.0),
                        padding: UiRect::all(Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        ..Default::default()
                    },
                    BackgroundColor(card_bg),
                    BorderColor::all(card_border),
                ))
                .id();

            commands.spawn((
                IntakeLobbyEntity,
                ChildOf(card),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(5.0),
                    ..Default::default()
                },
                BackgroundColor(swatch_color),
            ));
            commands.spawn((
                IntakeLobbyEntity,
                ChildOf(card),
                Text::new(env.display_name),
                TextFont {
                    font_size: FontSize::Px(14.5),
                    ..Default::default()
                },
                TextColor(KIOSK_INK_PRIMARY),
            ));
            commands.spawn((
                IntakeLobbyEntity,
                ChildOf(card),
                Text::new(env.tagline),
                TextFont {
                    font_size: FontSize::Px(12.5),
                    ..Default::default()
                },
                TextColor(KIOSK_INK_MUTED),
            ));
        }
    }

    let quick_row = spawn_kiosk_field_row(commands, grid_card, "Active Chamber");
    spawn_kiosk_button_tagged(
        commands,
        quick_row,
        IntakeButtonAction::CycleEnvironment,
        Some(IntakeLabel::EnvironmentValue),
        "Environment: Clinical Chamber",
    );
    spawn_kiosk_action_button(
        commands,
        quick_row,
        IntakeButtonAction::MatchChamberTheme,
        None,
        "Match Chamber Theme",
        KIOSK_ACCENT_TEAL,
    );

    // 2. Atmosphere, Visualizer, Fallback Mantras & Session End Behavior
    let card_atmo = spawn_kiosk_card(commands, parent, "ATMOSPHERE, VISUALIZER & PACING");

    let row_vis = spawn_kiosk_field_row(commands, card_atmo, "Focal Visualizer");
    spawn_kiosk_button_tagged(
        commands,
        row_vis,
        IntakeButtonAction::CycleVisualizer,
        Some(IntakeLabel::VisualizerValue),
        "Visualizer: Logarithmic Spiral",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_vis,
        IntakeButtonAction::CycleVisualizerPalette,
        Some(IntakeLabel::VisualizerPaletteValue),
        "Palette: Clinical Cyan",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_vis,
        IntakeButtonAction::ToggleVisualizerDirection,
        Some(IntakeLabel::VisualizerDirectionValue),
        "Flow: Inward",
    );

    let row_mantras = spawn_kiosk_field_row(commands, card_atmo, "Fallback Mantras");
    spawn_kiosk_button_tagged(
        commands,
        row_mantras,
        IntakeButtonAction::CycleMantraBank,
        Some(IntakeLabel::MantraBankValue),
        "Mantras: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_mantras,
        IntakeButtonAction::CycleMantraStyle,
        Some(IntakeLabel::MantraStyleValue),
        "Text: Soft Drift",
    );

    let row_protocol = spawn_kiosk_field_row(commands, card_atmo, "Pacing & Ending");
    spawn_kiosk_button_tagged(
        commands,
        row_protocol,
        IntakeButtonAction::ToggleConditioningMode,
        Some(IntakeLabel::ConditioningModeValue),
        "Mode: Active Resistance",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_protocol,
        IntakeButtonAction::ToggleEndBehavior,
        Some(IntakeLabel::EndBehaviorValue),
        "End Behavior: Aftercare Awakening",
    );
}
