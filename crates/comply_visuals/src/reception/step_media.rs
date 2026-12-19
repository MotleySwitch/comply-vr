use bevy::camera::visibility::Visibility;
#[cfg(not(target_arch = "wasm32"))]
use bevy::color::Color;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
#[cfg(not(target_arch = "wasm32"))]
use bevy::ui::AlignItems;
use bevy::ui::{
    BackgroundColor, BorderColor, Display, FlexDirection, FlexWrap, Node, UiRect, Val,
};

#[cfg(not(target_arch = "wasm32"))]
use crate::file_browser::BROWSER_PAGE_SIZE;
use crate::reception::types::{
    IntakeButtonAction, IntakeButtonBaseColor, IntakeLabel, IntakeLobbyEntity,
};
use crate::reception::layout::{
    KIOSK_ACCENT_TEAL, KIOSK_ACCENT_TEAL_SOFT, KIOSK_FIELD_BG, KIOSK_INK_MUTED, KIOSK_INK_PRIMARY,
    KIOSK_PAPER_BG, KIOSK_RULE_BORDER, spawn_kiosk_action_button, spawn_kiosk_button_tagged,
    spawn_kiosk_card, spawn_kiosk_field_row, spawn_kiosk_heading,
};
use crate::reception::state::{
    MediaSourceChoice, ReceptionLocalMediaPanel, ReceptionMediaChoiceCard,
    ReceptionVideoFormatBlock,
};

/// Step 2: Session Media choice (Open-Ended Mode vs Local Multi-Drive / Web BYOM) + conditional video overrides.
pub fn spawn_step_media(commands: &mut Commands, parent: Entity) {
    spawn_kiosk_heading(
        commands,
        parent,
        "STEP 2 OF 6 // SESSION MEDIA & SIDECARS",
        "Choose whether to run an Open-Ended session (procedural visuals, mantras & chamber synth until Safeword) or attach a local audio/video file.",
    );

    // 1. Two-card mode choice row
    let mode_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(10.0),
                ..Default::default()
            },
        ))
        .id();

    let open_card = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionMediaChoiceCard(MediaSourceChoice::OpenEnded),
            ChildOf(mode_row),
            Button,
            IntakeButtonAction::WizardSelectOpenEnded,
            IntakeButtonBaseColor(KIOSK_ACCENT_TEAL_SOFT),
            Node {
                width: Val::Percent(50.0),
                min_height: Val::Px(64.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.8)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_ACCENT_TEAL_SOFT),
            BorderColor::all(KIOSK_ACCENT_TEAL),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(open_card),
        Text::new("OPEN-ENDED MODE (NO MEDIA FILE)"),
        TextFont {
            font_size: FontSize::Px(15.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(open_card),
        Text::new("Pure chamber visuals, fallback mantras & ambience until you trigger Safeword."),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    let local_card = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionMediaChoiceCard(MediaSourceChoice::LocalFile),
            ChildOf(mode_row),
            Button,
            IntakeButtonAction::WizardSelectLocalMedia,
            IntakeButtonBaseColor(KIOSK_FIELD_BG),
            Node {
                width: Val::Percent(50.0),
                min_height: Val::Px(64.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_FIELD_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(local_card),
        Text::new("ATTACH LOCAL AUDIO OR VIDEO (100% OFFLINE)"),
        TextFont {
            font_size: FontSize::Px(15.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(local_card),
        Text::new("Browse all local drives (C:, D:, etc.) or drag & drop local media with optional sidecars."),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // 2. Current selection summary card (always visible on Step 2)
    let status_card = spawn_kiosk_card(commands, parent, "CURRENT ATTACHMENT");
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(status_card),
        IntakeLabel::SelectedFile,
        Text::new("Selected: None (Open-Ended Mode — Visuals, Mantras & Chamber Synth)"),
        TextFont {
            font_size: FontSize::Px(15.0),
            ..Default::default()
        },
        TextColor(KIOSK_ACCENT_TEAL),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(status_card),
        IntakeLabel::AttachedSidecar,
        Text::new("Sidecar: None (Fallback Mantra Bank)"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // 3. Local Media Picker / Multi-Drive Ledger / Web BYOM Drawer (visible when `LocalFile` or file attached)
    let media_drawer = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionLocalMediaPanel,
            ChildOf(parent),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_PAPER_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();

    let picker_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(media_drawer),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(8.0),
                row_gap: Val::Px(5.0),
                ..Default::default()
            },
        ))
        .id();
    #[cfg(target_arch = "wasm32")]
    let picker_label = "Browse Local Audio / Video...";
    #[cfg(not(target_arch = "wasm32"))]
    let picker_label = "Browse Computer...";
    spawn_kiosk_action_button(
        commands,
        picker_row,
        IntakeButtonAction::OpenNativeFilePicker,
        None,
        picker_label,
        KIOSK_ACCENT_TEAL,
    );
    spawn_kiosk_button_tagged(
        commands,
        picker_row,
        IntakeButtonAction::AttachSidecarFile,
        None,
        "Attach Sidecar (.comply.toml/.srt/.lrc)",
    );
    #[cfg(not(target_arch = "wasm32"))]
    spawn_kiosk_button_tagged(
        commands,
        picker_row,
        IntakeButtonAction::BrowserUp,
        None,
        "Parent Folder (..)",
    );
    #[cfg(not(target_arch = "wasm32"))]
    spawn_kiosk_button_tagged(
        commands,
        picker_row,
        IntakeButtonAction::BrowserDrives,
        None,
        "Drives",
    );
    spawn_kiosk_button_tagged(
        commands,
        picker_row,
        IntakeButtonAction::ClearSelectedMedia,
        None,
        "Clear / Switch to Open-Ended",
    );

    #[cfg(target_arch = "wasm32")]
    {
        let drop_box = commands
            .spawn((
                IntakeLobbyEntity,
                ChildOf(media_drawer),
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    ..Default::default()
                },
                BackgroundColor(KIOSK_PAPER_BG),
                BorderColor::all(KIOSK_ACCENT_TEAL),
            ))
            .id();
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(drop_box),
            Text::new("BROWSER BYOM DROP ZONE (100% LOCAL IN-BROWSER PLAYBACK)"),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..Default::default()
            },
            TextColor(KIOSK_ACCENT_TEAL),
        ));
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(drop_box),
            Text::new(
                "Drag & drop local audio (.mp3, .wav, .ogg, .flac, .m4a, .aac), video (.mp4, .webm, .mov — Flat, VR180 SBS/TB, VR360), and optional sidecar (.comply.toml, .srt, .lrc) onto this window. Zero uploads; zero filenames saved.",
            ),
            TextFont {
                font_size: FontSize::Px(13.5),
                ..Default::default()
            },
            TextColor(KIOSK_INK_MUTED),
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(media_drawer),
            IntakeLabel::CurrentDirectory,
            Text::new("Folder: ..."),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..Default::default()
            },
            TextColor(KIOSK_INK_MUTED),
        ));

        let ledger = commands
            .spawn((
                IntakeLobbyEntity,
                ChildOf(media_drawer),
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(3.0),
                    padding: UiRect::all(Val::Px(4.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..Default::default()
                },
                BackgroundColor(KIOSK_PAPER_BG),
                BorderColor::all(KIOSK_RULE_BORDER),
            ))
            .id();
        for idx in 0..BROWSER_PAGE_SIZE {
            let row_bg = if idx % 2 == 0 {
                Color::srgb(0.965, 0.953, 0.925)
            } else {
                Color::srgb(0.935, 0.922, 0.890)
            };
            let row_btn = commands
                .spawn((
                    IntakeLobbyEntity,
                    ChildOf(ledger),
                    Button,
                    IntakeButtonAction::BrowserRow(idx),
                    IntakeButtonBaseColor(row_bg),
                    Node {
                        width: Val::Percent(100.0),
                        min_height: Val::Px(36.0),
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..Default::default()
                    },
                    BackgroundColor(row_bg),
                    BorderColor::all(KIOSK_RULE_BORDER),
                ))
                .id();
            commands.spawn((
                IntakeLobbyEntity,
                ChildOf(row_btn),
                IntakeLabel::BrowserRowText(idx),
                Text::new("—"),
                TextFont {
                    font_size: FontSize::Px(14.5),
                    ..Default::default()
                },
                TextColor(KIOSK_INK_PRIMARY),
            ));
        }

        let page_row = commands
            .spawn((
                IntakeLobbyEntity,
                ChildOf(media_drawer),
                Node {
                    column_gap: Val::Px(10.0),
                    flex_direction: FlexDirection::Row,
                    ..Default::default()
                },
            ))
            .id();
        spawn_kiosk_button_tagged(
            commands,
            page_row,
            IntakeButtonAction::BrowserPrevPage,
            None,
            "< Prev",
        );
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(page_row),
            IntakeLabel::PageIndicator,
            Text::new("Page 1 / 1"),
            TextFont {
                font_size: FontSize::Px(14.5),
                ..Default::default()
            },
            TextColor(KIOSK_INK_PRIMARY),
        ));
        spawn_kiosk_button_tagged(
            commands,
            page_row,
            IntakeButtonAction::BrowserNextPage,
            None,
            "Next >",
        );
    }

    // 4. Contextual Video Format Overrides (hidden unless a video file is selected!)
    let video_block = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionVideoFormatBlock,
            ChildOf(parent),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_PAPER_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(video_block),
        Text::new("VIDEO PROJECTION & STEREO LAYOUT (AUTO-DETECTED FROM FILENAME)"),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    let proj_row = spawn_kiosk_field_row(commands, video_block, "Format Override");
    spawn_kiosk_button_tagged(
        commands,
        proj_row,
        IntakeButtonAction::CycleVideoProjection,
        Some(IntakeLabel::VideoProjectionValue),
        "Video: Curved Monolith (Auto)",
    );
    spawn_kiosk_button_tagged(
        commands,
        proj_row,
        IntakeButtonAction::CycleVideoStereo,
        Some(IntakeLabel::VideoStereoValue),
        "Stereo: Mono (2D)",
    );
}
