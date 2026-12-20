use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, Display, FlexDirection, FlexWrap, JustifyContent,
    Node, UiRect, Val,
};
use comply_dsp::MIC_BREATH_PRIVACY_NOTE;
use comply_safety::PHOTIC_MEDICAL_WARNING;

use crate::reception::layout::{
    KIOSK_ACCENT_TEAL, KIOSK_CHECKBOX_BG, KIOSK_DANGER_ACCENT, KIOSK_FIELD_BG, KIOSK_INK_MUTED,
    KIOSK_INK_PRIMARY, KIOSK_RULE_BORDER, KIOSK_WAIVER_BORDER, spawn_kiosk_action_button,
    spawn_kiosk_button_tagged, spawn_kiosk_card, spawn_kiosk_collapsible_card,
    spawn_kiosk_field_row, spawn_kiosk_heading, spawn_kiosk_styled_button,
};
use crate::reception::state::{ModulesTab, ReceptionModulesTabButton, ReceptionModulesTabPane};
use crate::reception::types::{
    IntakeButtonAction, IntakeButtonBaseColor, IntakeFormSection, IntakeLabel, IntakeLobbyEntity,
};

/// Step 5: Tabbed Optional Conditioning Protocols (`Tab A`) & Audio / Hardware / Addendum A (`Tab B`).
pub fn spawn_step_modules(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 5 OF 6 // OPTIONAL PROTOCOLS & EXTERNAL HARDWARE",
        "All optional conditioning modules default Off. External audio/hardware gear remains strictly local.",
    );

    // 1. Sub-Tab Selector Bar
    let tab_bar = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(8.0),
                row_gap: Val::Px(6.0),
                ..Default::default()
            },
        ))
        .id();

    for (tab, label_tag, text, active) in [
        (
            ModulesTab::Protocols,
            IntakeLabel::WizardModulesTabProtocols,
            "Tab A: Conditioning Protocols (All Off)",
            true,
        ),
        (
            ModulesTab::AudioAndDevices,
            IntakeLabel::WizardModulesTabHardware,
            "Tab B: Audio, Ambience & Devices",
            false,
        ),
    ] {
        let (bg, fg, border) = if active {
            (KIOSK_ACCENT_TEAL, Color::WHITE, KIOSK_INK_PRIMARY)
        } else {
            (KIOSK_FIELD_BG, KIOSK_INK_PRIMARY, KIOSK_RULE_BORDER)
        };
        let btn = commands
            .spawn((
                IntakeLobbyEntity,
                ReceptionModulesTabButton(tab),
                ChildOf(tab_bar),
                Button,
                IntakeButtonAction::WizardSelectModulesTab(tab.index()),
                IntakeButtonBaseColor(bg),
                Node {
                    padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                    min_height: Val::Px(40.0),
                    border: UiRect::all(Val::Px(1.5)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..Default::default()
                },
                BackgroundColor(bg),
                BorderColor::all(border),
            ))
            .id();
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(btn),
            label_tag,
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(15.0),
                ..Default::default()
            },
            TextColor(fg),
        ));
    }

    // 2. Tab A Pane — Conditioning Protocols
    let pane_a = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionModulesTabPane(ModulesTab::Protocols),
            ChildOf(parent),
            Visibility::Inherited,
            Node {
                width: Val::Percent(100.0),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                ..Default::default()
            },
        ))
        .id();

    let card_gaze = spawn_kiosk_card(commands, pane_a, "GAZE & COMPLIANCE REFLEXES");
    let row_focus = spawn_kiosk_field_row(commands, card_gaze, "Focus & Prompts");
    spawn_kiosk_button_tagged(
        commands,
        row_focus,
        IntakeButtonAction::CycleFocusLock,
        Some(IntakeLabel::FocusLockValue),
        "Focus Lock: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_focus,
        IntakeButtonAction::CycleNodCompliance,
        Some(IntakeLabel::NodComplianceValue),
        "Nod Prompts: Off",
    );

    let row_enforce = spawn_kiosk_field_row(commands, card_gaze, "Gaze Enforcement");
    spawn_kiosk_button_tagged(
        commands,
        row_enforce,
        IntakeButtonAction::CycleGazePunishment,
        Some(IntakeLabel::GazePunishmentValue),
        "Gaze Enforcement: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_enforce,
        IntakeButtonAction::TogglePauseMediaOnLookAway,
        Some(IntakeLabel::PauseOnLookAwayValue),
        "Pause Media on Look-Away: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_enforce,
        IntakeButtonAction::ToggleGazePunishmentIntiface,
        Some(IntakeLabel::GazePunishmentIntifaceValue),
        "Intiface Look-Away Mode: Pleasure Denial",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_gaze),
        IntakeLabel::StepModulesPainfulNote,
        Text::new(
            "Opt-in correction: Mild/Strict use a 0.8s grace window. Painful Harsh Aversion (0.35s grace, 1.8-3.6 kHz <= -8 dB, peripheral glare, staccato max-cap bursts; 0ms safeword cutoff) requires explicit Step 6 Sign-Off confirmation.",
        ),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    let card_depth = spawn_kiosk_card(commands, pane_a, "DEPTH, DRIFT & SENSORY LAYERING");
    let row_depth = spawn_kiosk_field_row(commands, card_depth, "Optional Modules");
    spawn_kiosk_button_tagged(
        commands,
        row_depth,
        IntakeButtonAction::CycleMindDrain,
        Some(IntakeLabel::MindDrainValue),
        "Mind Drain: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_depth,
        IntakeButtonAction::CycleFractionation,
        Some(IntakeLabel::FractionationValue),
        "Fractionation: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_depth,
        IntakeButtonAction::CycleCognitiveOverload,
        Some(IntakeLabel::CognitiveOverloadValue),
        "Split-Mind Overload: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_depth,
        IntakeButtonAction::CycleUnreliableReality,
        Some(IntakeLabel::UnreliableRealityValue),
        "Reality Drift: Off",
    );

    // 3. Tab B Pane — Audio, Ambience & External Hardware (starts hidden)
    let pane_b = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionModulesTabPane(ModulesTab::AudioAndDevices),
            ChildOf(parent),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                ..Default::default()
            },
        ))
        .id();

    let card_audio = spawn_kiosk_card(commands, pane_b, "CHAMBER AUDIO & SYNTH AMBIENCE");
    let row_audio = spawn_kiosk_field_row(commands, card_audio, "Room Synth & Hum");
    spawn_kiosk_button_tagged(
        commands,
        row_audio,
        IntakeButtonAction::ToggleChamberHum,
        Some(IntakeLabel::ChamberHumValue),
        "Hum: On (-6 dB)",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_audio,
        IntakeButtonAction::CycleNoiseBed,
        Some(IntakeLabel::NoiseBedValue),
        "Noise: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_audio,
        IntakeButtonAction::CycleBinauralBeat,
        Some(IntakeLabel::BinauralBeatValue),
        "Beat: Off",
    );

    let row_gain = spawn_kiosk_field_row(commands, card_audio, "Synth Level");
    spawn_kiosk_button_tagged(
        commands,
        row_gain,
        IntakeButtonAction::SynthGainDown,
        None,
        "-",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(row_gain),
        IntakeLabel::SynthGainValue,
        Text::new("Synth Bed Gain: 20%"),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    spawn_kiosk_button_tagged(
        commands,
        row_gain,
        IntakeButtonAction::SynthGainUp,
        None,
        "+",
    );

    let card_mic = spawn_kiosk_card(commands, pane_b, "BREATH SENSOR (RAM-ONLY)");
    let row_mic = spawn_kiosk_field_row(commands, card_mic, "Microphone Sync");
    spawn_kiosk_button_tagged(
        commands,
        row_mic,
        IntakeButtonAction::ToggleMicBreathSync,
        Some(IntakeLabel::MicBreathSyncValue),
        "Mic Breath Sync (Exp): Off",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_mic),
        Text::new(MIC_BREATH_PRIVACY_NOTE),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    let card_hw = spawn_kiosk_card(commands, pane_b, "EXTERNAL HAPTICS // INTIFACE CENTRAL");
    let row_intiface1 = spawn_kiosk_field_row(commands, card_hw, "Connection");
    spawn_kiosk_button_tagged(
        commands,
        row_intiface1,
        IntakeButtonAction::ToggleIntiface,
        Some(IntakeLabel::IntifaceToggleValue),
        "Intiface: Off",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_intiface1,
        IntakeButtonAction::IntifaceScan,
        None,
        "Scan",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_intiface1,
        IntakeButtonAction::IntifaceTestPulse,
        None,
        "Test 25%",
    );

    let row_intiface2 = spawn_kiosk_field_row(commands, card_hw, "External Drive");
    spawn_kiosk_button_tagged(
        commands,
        row_intiface2,
        IntakeButtonAction::CycleIntifaceDriveMode,
        Some(IntakeLabel::IntifaceDriveValue),
        "Drive: Audio + Breath",
    );
    spawn_kiosk_button_tagged(
        commands,
        row_intiface2,
        IntakeButtonAction::IntifaceCapDown,
        None,
        "-",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(row_intiface2),
        IntakeLabel::IntifaceCapValue,
        Text::new("Cap: 75%"),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    spawn_kiosk_button_tagged(
        commands,
        row_intiface2,
        IntakeButtonAction::IntifaceCapUp,
        None,
        "+",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_hw),
        IntakeLabel::IntifaceStatusValue,
        Text::new("Intiface Central: Off (localhost ws://127.0.0.1:12345)"),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
    #[cfg(target_arch = "wasm32")]
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card_hw),
        Text::new(
            "Web Note: Local Intiface (ws://127.0.0.1:12345) works over HTTPS in Chromium & Firefox; Safari blocks ws:// from https:// (use local http://localhost on Safari). Mic Sync requests browser permission only when toggled On during an active session, processes RMS strictly in RAM, and releases the mic immediately on toggle-off or Safeword.",
        ),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // Collapsible Addendum A — Flashing Entrainment Headset (RAM-only two-step waiver)
    let sec_photic = spawn_kiosk_collapsible_card(
        commands,
        pane_b,
        IntakeFormSection::PhoticAddendum,
        IntakeButtonAction::ToggleSectionPhoticAddendum,
        IntakeLabel::SectionPhoticHeader,
        "[+] ADDENDUM A. FLASHING ENTRAINMENT HEADSET (PSE WAIVER — Locked)",
        true,
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(sec_photic),
        Text::new(PHOTIC_MEDICAL_WARNING),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(crate::reception::layout::KIOSK_INK_WARN),
    ));

    let photic_gate_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(sec_photic),
            Node {
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                ..Default::default()
            },
        ))
        .id();
    spawn_kiosk_styled_button(
        commands,
        photic_gate_row,
        IntakeButtonAction::TogglePhoticWaiverAck,
        Some(IntakeLabel::PhoticWaiverAckText),
        "[ ] Acknowledge PSE Medical Warning",
        KIOSK_CHECKBOX_BG,
        KIOSK_INK_PRIMARY,
        KIOSK_WAIVER_BORDER,
    );
    spawn_kiosk_action_button(
        commands,
        photic_gate_row,
        IntakeButtonAction::HoldPhoticUnlock,
        Some(IntakeLabel::PhoticUnlockButtonText),
        "Hold 1.5s to Unlock (Session Only)",
        KIOSK_DANGER_ACCENT,
    );

    let photic_row1 = spawn_kiosk_field_row(commands, sec_photic, "Visor Arm & Mode");
    spawn_kiosk_button_tagged(
        commands,
        photic_row1,
        IntakeButtonAction::TogglePhoticEnabled,
        Some(IntakeLabel::PhoticToggleValue),
        "Visor: Locked",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row1,
        IntakeButtonAction::CyclePhoticProgram,
        Some(IntakeLabel::PhoticProgramValue),
        "Prog: Theta (8 -> 5.5 Hz)",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row1,
        IntakeButtonAction::CyclePhoticDisplayMode,
        Some(IntakeLabel::PhoticModeValue),
        "Mode: Peripheral Ring",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row1,
        IntakeButtonAction::CyclePhoticVisorStyle,
        Some(IntakeLabel::PhoticVisorStyleValue),
        "Visor Style: Clinical Visor",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row1,
        IntakeButtonAction::TogglePhoticPeripheralBlock,
        Some(IntakeLabel::PhoticPeripheralBlockValue),
        "Visor Seal: Full Block",
    );

    let photic_row2 = spawn_kiosk_field_row(commands, sec_photic, "Visor Parameters");
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::CyclePhoticWaveform,
        Some(IntakeLabel::PhoticWaveformValue),
        "Wave: Sinusoidal",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::TogglePhoticBinauralLock,
        Some(IntakeLabel::PhoticBinauralLockValue),
        "Beat Lock: On",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::PhoticBrightnessDown,
        None,
        "-",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(photic_row2),
        IntakeLabel::PhoticBrightnessValue,
        Text::new("Bri: 30%"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::PhoticBrightnessUp,
        None,
        "+",
    );
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::PhoticHzDown,
        None,
        "-",
    );
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(photic_row2),
        IntakeLabel::PhoticHzValue,
        Text::new("6.0 Hz"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    spawn_kiosk_button_tagged(
        commands,
        photic_row2,
        IntakeButtonAction::PhoticHzUp,
        None,
        "+",
    );

    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(sec_photic),
        IntakeLabel::PhoticCautionNotice,
        Text::new("Locked (RAM-only waiver required each launch; BYOM video stays PSE-damped)."),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
}
