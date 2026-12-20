use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::Text;

use crate::reception::layout::{
    KIOSK_ACCENT_TEAL, KIOSK_INK_MUTED, spawn_kiosk_action_button, spawn_kiosk_button_tagged,
    spawn_kiosk_card, spawn_kiosk_field_row, spawn_kiosk_heading,
};
use crate::reception::types::{IntakeButtonAction, IntakeLabel, IntakeLobbyEntity};

/// Step 4: Seated Posture, Contextual 3D Chair Armrest Alignment (`FEAT-41`), & Desktop 3D Output.
pub fn spawn_step_fit(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 4 OF 6 // POSTURE, CHAIR FIT & DISPLAY",
        "Match your seated horizon and physical chair armrests — 3D alignment guides illuminate beside your chair during this step.",
    );

    // 1. Seated Posture & Horizon Calibration
    let card_posture = spawn_kiosk_card(commands, parent, "SEATED POSTURE & HORIZON CALIBRATION");
    let row_posture = spawn_kiosk_field_row(commands, card_posture, "Seated Posture");
    spawn_kiosk_button_tagged(
        commands,
        row_posture,
        IntakeButtonAction::TogglePostureMode,
        Some(IntakeLabel::PostureModeValue),
        "Posture: Reclined",
    );
    spawn_kiosk_action_button(
        commands,
        row_posture,
        IntakeButtonAction::CalibratePosture,
        None,
        "Calibrate Posture [C]",
        KIOSK_ACCENT_TEAL,
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_posture),
        IntakeLabel::CalibrationStatus,
        Text::new("Posture: Default (click Calibrate Posture or press C)"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // 2. Real-Life Chair Armrest Alignment & Elastic Restraints (`FEAT-41`)
    let card_armrests =
        spawn_kiosk_card(commands, parent, "CHAIR ARMREST ALIGNMENT (REAL-LIFE FIT)");
    let row_capture = spawn_kiosk_field_row(commands, card_armrests, "Armrest Capture");
    spawn_kiosk_action_button(
        commands,
        row_capture,
        IntakeButtonAction::AlignArmrestsToHands,
        Some(IntakeLabel::ArmrestAlignButton),
        "Align Armrests to Hands (2.5s)",
        KIOSK_ACCENT_TEAL,
    );
    spawn_kiosk_button_tagged(
        commands,
        row_capture,
        IntakeButtonAction::ToggleArmrestPreview,
        Some(IntakeLabel::ArmrestPreviewToggle),
        "Preview: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_capture,
        IntakeButtonAction::ResetArmrests,
        None,
        "Reset",
    );

    let row_tune = spawn_kiosk_field_row(commands, card_armrests, "Fine Tune (+/-2cm)");
    for (action, label) in [
        (IntakeButtonAction::ArmrestWidthDown, "W-"),
        (IntakeButtonAction::ArmrestWidthUp, "W+"),
        (IntakeButtonAction::ArmrestHeightDown, "H-"),
        (IntakeButtonAction::ArmrestHeightUp, "H+"),
        (IntakeButtonAction::ArmrestDepthDown, "D-"),
        (IntakeButtonAction::ArmrestDepthUp, "D+"),
    ] {
        spawn_kiosk_button_tagged(commands, row_tune, action, None, label);
    }

    let row_tether = spawn_kiosk_field_row(commands, card_armrests, "Elastic Restraints");
    spawn_kiosk_button_tagged(
        commands,
        row_tether,
        IntakeButtonAction::ToggleElasticRestraintHaptics,
        Some(IntakeLabel::ElasticRestraintHapticsValue),
        "Elastic Pull Haptics: On",
    );

    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_armrests),
        IntakeLabel::ArmrestSummaryValue,
        Text::new("Armrests: W +/-44cm | H 75cm | D -34cm (Hold Both Grips 0.6s in VR)"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // 3. Desktop 3D / AR Glasses Stereo Display & OpenXR VR Desktop Mirror
    let card_display = spawn_kiosk_card(commands, parent, "DISPLAY, 3D GLASSES & VR MIRROR");
    let row_display = spawn_kiosk_field_row(commands, card_display, "Stereo Output");
    spawn_kiosk_button_tagged(
        commands,
        row_display,
        IntakeButtonAction::CycleStereoDesktopMode,
        Some(IntakeLabel::StereoDesktopModeValue),
        "3D Glasses: Off (2D) [F9]",
    );
    let row_mirror = spawn_kiosk_field_row(commands, card_display, "VR Desktop Mirror");
    spawn_kiosk_button_tagged(
        commands,
        row_mirror,
        IntakeButtonAction::CycleVrMirrorMode,
        Some(IntakeLabel::VrMirrorModeValue),
        "VR Mirror: Left Eye [F8]",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_mirror,
        IntakeButtonAction::ToggleVrMirrorFraming,
        Some(IntakeLabel::VrMirrorFramingValue),
        "Framing: Fill 16:9 [F7]",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_display),
        Text::new(
            "OpenXR VR Mirror: [F8] Left / Right / Both / Off, [F7] Fill 16:9 / Full Eye FOV, [F11] fullscreen. Desktop/AR: [F9] 3D, [ / ] IPD, [F10] swap eyes.",
        ),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
}
