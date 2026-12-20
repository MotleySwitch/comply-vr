use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::Text;

use crate::reception::layout::{
    KIOSK_INK_MUTED, KIOSK_INK_PRIMARY, spawn_kiosk_button_tagged, spawn_kiosk_card,
    spawn_kiosk_field_row, spawn_kiosk_heading,
};
use crate::reception::types::{IntakeButtonAction, IntakeLabel, IntakeLobbyEntity};

/// Step 1: Reception Check-In Welcome, RAM-only Subject Designation, and Saved Configuration Overview.
pub fn spawn_step_welcome(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 1 OF 6 // RECEPTION CHECK-IN",
        "Welcome to the intake lounge. All preferences stay 100% local and offline. Step through the check-in kiosk below at your own pace.",
    );

    let card_desig = spawn_kiosk_card(
        commands,
        parent,
        "SUBJECT IDENTIFICATION (STRICTLY RAM-ONLY)",
    );
    let row_desig = spawn_kiosk_field_row(commands, card_desig, "Subject Label");
    spawn_kiosk_button_tagged(
        commands,
        row_desig,
        IntakeButtonAction::CycleSessionDesignation,
        Some(IntakeLabel::SessionDesignationValue),
        "Designation (RAM): Auto (Chamber)",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_desig),
        Text::new(
            "Session designation is used only in-chamber during this session and is never written to disk or localStorage.",
        ),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    let card_summary = spawn_kiosk_card(commands, parent, "CURRENT SAVED PROFILE SNAPSHOT");
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_summary),
        IntakeLabel::WizardWelcomeSummary,
        Text::new(
            "Chamber: Clinical Chamber · Media: Open-Ended Mode · Safety: Tier 1 Strict Safe · Modules: 0 Active",
        ),
        TextFont {
            font_size: FontSize::Px(15.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_summary),
        Text::new(
            "Click Continue -> below to select Session Media (or confirm Open-Ended Mode), inspect Chamber Atmosphere, verify Chair Fit, review Modules, and Sign Off.",
        ),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
}
