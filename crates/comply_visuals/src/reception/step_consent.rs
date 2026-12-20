use bevy::camera::visibility::Visibility;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::Text;
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, Display, FlexDirection, FlexWrap, JustifyContent,
    Node, UiRect, Val,
};

use crate::reception::layout::{
    KIOSK_ACCENT_STAMP, KIOSK_CHECKBOX_BG, KIOSK_INK_OK, KIOSK_INK_PRIMARY, KIOSK_INK_WARN,
    KIOSK_SAFEWORD_BG, KIOSK_SAFEWORD_BORDER, KIOSK_WAIVER_BG, KIOSK_WAIVER_BORDER,
    spawn_kiosk_action_button, spawn_kiosk_button_tagged, spawn_kiosk_card, spawn_kiosk_field_row,
    spawn_kiosk_heading, spawn_kiosk_styled_button,
};
use crate::reception::state::{ReceptionPainfulConsentGate, ReceptionTier3ConsentGate};
use crate::reception::types::{IntakeButtonAction, IntakeLabel, IntakeLobbyEntity};

/// Step 6: Session Dossier Review, PSE Tier & Conditional Consent Gates, & Chamber Entry Sign-Off.
pub fn spawn_step_consent(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 6 OF 6 // SAFETY REVIEW & INTAKE SIGN-OFF",
        "Review your session dossier below (use <- Back anytime to revise), confirm required safety notices, and sign in.",
    );

    // 1. Read-Only Session Dossier Summary
    let card_dossier = spawn_kiosk_card(commands, parent, "SESSION DOSSIER (READ-ONLY REVIEW)");
    for (tag, initial) in [
        (
            IntakeLabel::DossierMediaSummary,
            "Media: Open-Ended Mode (Visuals, Mantras & Synth — Exit via Safeword)",
        ),
        (
            IntakeLabel::DossierChamberSummary,
            "Chamber: Clinical Chamber · Active Resistance · Aftercare Awakening · Logarithmic Spiral",
        ),
        (
            IntakeLabel::DossierFitSummary,
            "Chair Fit & Display: Reclined · Armrests W +/-44cm / H 75cm / D -34cm · 2D Display",
        ),
        (
            IntakeLabel::DossierProtocolsSummary,
            "Protocols & Gear: All Modules Off · Hum On · Intiface Off · Entrainment Visor Locked",
        ),
    ] {
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(card_dossier),
            tag,
            Text::new(initial),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..Default::default()
            },
            TextColor(KIOSK_INK_PRIMARY),
        ));
    }

    // 2. Photosensitivity Safety Tier & Dynamic Conditional Consent Gates
    let card_safety = spawn_kiosk_card(
        commands,
        parent,
        "PHOTOSENSITIVITY (PSE) TIER & CONDITIONAL CONSENT",
    );
    let row_tier = spawn_kiosk_field_row(commands, card_safety, "PSE Safety Tier");
    spawn_kiosk_button_tagged(
        commands,
        row_tier,
        IntakeButtonAction::CyclePhotosensitivityTier,
        Some(IntakeLabel::SafetyTierValue),
        "Safety: Tier 1: Strict Safe (Default)",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_safety),
        IntakeLabel::SafetyTierNotice,
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_WARN),
    ));

    // Conditional Tier 3 Expanded Hypno Notice (shown strictly when Tier 3 is selected)
    let tier3_gate = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionTier3ConsentGate,
            ChildOf(card_safety),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_WAIVER_BG),
            BorderColor::all(KIOSK_WAIVER_BORDER),
        ))
        .id();
    spawn_kiosk_styled_button(
        commands,
        tier3_gate,
        IntakeButtonAction::ToggleExpandedHypnoAck,
        Some(IntakeLabel::ExpandedAckText),
        "[ ] Click to acknowledge Tier 3 Expanded Hypno PSE warning",
        KIOSK_CHECKBOX_BG,
        KIOSK_INK_PRIMARY,
        KIOSK_WAIVER_BORDER,
    );

    // Conditional Painful Aversion Notice (shown strictly when Painful gaze punishment is selected)
    let painful_gate = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionPainfulConsentGate,
            ChildOf(card_safety),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_WAIVER_BG),
            BorderColor::all(KIOSK_WAIVER_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(painful_gate),
        IntakeLabel::DossierPainfulCapHint,
        Text::new(
            "Session-Scoped Consent Required: Painful Look-Away Aversion sends up to your 75% Intiface Cap and 1.8-3.6 kHz <= -8 dB audio cues (never persisted across sessions).",
        ),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_WARN),
    ));
    spawn_kiosk_styled_button(
        commands,
        painful_gate,
        IntakeButtonAction::TogglePainfulPunishmentAck,
        Some(IntakeLabel::PainfulPunishmentAckText),
        "[ ] Click to confirm consent for Painful Harsh Aversion (check Intiface Cap first!)",
        KIOSK_CHECKBOX_BG,
        KIOSK_INK_PRIMARY,
        KIOSK_WAIVER_BORDER,
    );

    // 3. Prominent Safeword Briefing Card
    let safeword_card = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_SAFEWORD_BG),
            BorderColor::all(KIOSK_SAFEWORD_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(safeword_card),
        Text::new("SAFEWORD & EMERGENCY EJECT BRIEFING"),
        TextFont {
            font_size: FontSize::Px(15.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(safeword_card),
        Text::new(
            "Exit immediately at any moment via Dual Menu + Triggers, [Shift+Backspace], double-tap [Esc]/[Backspace], or the top-right Emergency Eject button: 0ms haptic & photic cutoff, 150ms smooth audio ramp-down, and instant sunlit Safe Room.",
        ),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));

    // 4. Readiness Checklist & Final Reception Sign-Off Button
    let auth_card = spawn_kiosk_card(commands, parent, "CHECK-IN AUTHORIZATION");
    let auth_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(auth_card),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(12.0),
                row_gap: Val::Px(6.0),
                ..Default::default()
            },
        ))
        .id();

    let checklist = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(auth_row),
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(14.0),
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(checklist),
        IntakeLabel::ChecklistMediaStatus,
        Text::new("[X] Open-Ended Mode (No Media — Exit via Safeword)"),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_OK),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(checklist),
        IntakeLabel::ChecklistSafetyStatus,
        Text::new("[X] Safety Tier Confirmed"),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_OK),
    ));

    let actions_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(auth_row),
            Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(10.0),
                row_gap: Val::Px(6.0),
                align_items: AlignItems::Center,
                ..Default::default()
            },
        ))
        .id();

    let copy_label = if cfg!(target_arch = "wasm32") {
        "Copy Launch URL Params"
    } else {
        "Copy CLI Arguments"
    };
    spawn_kiosk_styled_button(
        commands,
        actions_row,
        IntakeButtonAction::CopyCliArguments,
        Some(IntakeLabel::CopyCliArgumentsLabel),
        copy_label,
        crate::reception::layout::KIOSK_FIELD_BG,
        KIOSK_INK_PRIMARY,
        crate::reception::layout::KIOSK_RULE_BORDER,
    );

    spawn_kiosk_action_button(
        commands,
        actions_row,
        IntakeButtonAction::ConfirmConsentAndStart,
        Some(IntakeLabel::StartButtonLabel),
        "Sign Check-In & Enter Chamber",
        KIOSK_ACCENT_STAMP,
    );
}
