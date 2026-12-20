use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::system::Commands;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, Display, FlexDirection, FlexWrap, JustifyContent,
    Node, Overflow, PositionType, ScrollPosition, UiRect, Val,
};

use crate::reception::state::{
    ReceptionNavBackButton, ReceptionNavNextButton, ReceptionStep, ReceptionStepBody,
    ReceptionStepRailPill,
};
use crate::reception::types::{
    IntakeButtonAction, IntakeButtonBaseColor, IntakeCollapsibleBody, IntakeFormSection,
    IntakeLabel, IntakeLobbyEntity, IntakeScrollPane,
};
use crate::reception::{
    step_chamber, step_consent, step_fit, step_media, step_modules, step_welcome,
};

// Warm modern wellness / clinical Reception Lounge kiosk palette (`FEAT-54`).
pub const KIOSK_PAPER_BG: Color = Color::srgba(0.957, 0.941, 0.906, 0.96);
pub const KIOSK_CARD_BG: Color = Color::srgb(0.984, 0.976, 0.953);
pub const KIOSK_FIELD_BG: Color = Color::srgb(0.922, 0.906, 0.870);
pub const KIOSK_RULE_BORDER: Color = Color::srgb(0.788, 0.765, 0.714);
pub const KIOSK_INK_PRIMARY: Color = Color::srgb(0.118, 0.137, 0.169);
pub const KIOSK_INK_MUTED: Color = Color::srgb(0.373, 0.408, 0.467);
pub const KIOSK_INK_OK: Color = Color::srgb(0.086, 0.459, 0.365);
pub const KIOSK_INK_WARN: Color = Color::srgb(0.620, 0.259, 0.086);
pub const KIOSK_ACCENT_TEAL: Color = Color::srgb(0.082, 0.447, 0.478);
pub const KIOSK_ACCENT_TEAL_SOFT: Color = Color::srgb(0.863, 0.933, 0.929);
pub const KIOSK_ACCENT_STAMP: Color = Color::srgb(0.106, 0.471, 0.365);
pub const KIOSK_PILL_LOCKED_BG: Color = Color::srgb(0.895, 0.878, 0.842);
pub const KIOSK_PILL_DONE_BG: Color = Color::srgb(0.878, 0.941, 0.914);
pub const KIOSK_SAFEWORD_BG: Color = Color::srgb(0.945, 0.929, 0.882);
pub const KIOSK_SAFEWORD_BORDER: Color = Color::srgb(0.680, 0.630, 0.520);
pub const KIOSK_WAIVER_BG: Color = Color::srgb(0.972, 0.942, 0.906);
pub const KIOSK_WAIVER_BORDER: Color = Color::srgb(0.604, 0.353, 0.071);
pub const KIOSK_DANGER_ACCENT: Color = Color::srgb(0.545, 0.180, 0.180);
pub const KIOSK_CHECKBOX_BG: Color = Color::srgb(0.968, 0.960, 0.938);

/// Spawns the diegetic check-in form framing Steps 1–6 (desktop/Web/SBS centered tablet wrapper).
pub fn spawn_reception_wizard_ui(commands: &mut Commands) {
    spawn_reception_wizard_ui_for_mode(commands, false);
}

/// Spawns the diegetic Reception Intake form:
/// - In OpenXR VR (`is_openxr == true`): edge-to-edge cream cardstock (`100% x 100%`) mapped onto the close-range `ReceptionClipboard` sheet (`0.66m x 0.37125m`).
/// - In Desktop / Web / SBS (`is_openxr == false`): centered clipboard card over the live 3D Reception Lounge.
pub fn spawn_reception_wizard_ui_for_mode(commands: &mut Commands, is_openxr: bool) {
    let root = commands
        .spawn((
            IntakeLobbyEntity,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(if is_openxr { 0.0 } else { 14.0 })),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    let shell_bg = if is_openxr {
        Color::srgba(0.962, 0.946, 0.912, 0.995)
    } else {
        KIOSK_PAPER_BG
    };

    let shell = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(root),
            Node {
                width: if is_openxr {
                    Val::Percent(100.0)
                } else {
                    Val::Px(1160.0)
                },
                max_width: if is_openxr {
                    Val::Percent(100.0)
                } else {
                    Val::Percent(95.0)
                },
                height: if is_openxr {
                    Val::Percent(100.0)
                } else {
                    Val::Percent(94.0)
                },
                max_height: if is_openxr {
                    Val::Percent(100.0)
                } else {
                    Val::Px(900.0)
                },
                padding: UiRect::all(Val::Px(if is_openxr { 12.0 } else { 14.0 })),
                row_gap: Val::Px(10.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(if is_openxr { 3.0 } else { 2.0 })),
                ..Default::default()
            },
            BackgroundColor(shell_bg),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();

    // Subtle brushed-steel top clipboard clip strip on flatscreen/desktop views (3D OpenXR has physical clip geometry).
    if !is_openxr {
        commands.spawn((
            IntakeLobbyEntity,
            ChildOf(shell),
            Node {
                width: Val::Px(180.0),
                height: Val::Px(6.0),
                align_self: bevy::ui::AlignSelf::Center,
                margin: UiRect::bottom(Val::Px(2.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.64, 0.67, 0.72)),
        ));
    }

    // --- 1. RECEPTION MASTHEAD & LINEAR STEP RAIL ---
    let header = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(shell),
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::bottom(Val::Px(8.0)),
                border: UiRect::bottom(Val::Px(1.5)),
                ..Default::default()
            },
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();

    let title_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(header),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(12.0),
                row_gap: Val::Px(4.0),
                ..Default::default()
            },
        ))
        .id();

    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(title_row),
        Text::new("SUBJECT INTAKE CLIPBOARD // FORM CVR-02"),
        TextFont {
            font_size: FontSize::Px(if is_openxr { 22.0 } else { 20.0 }),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    let right_meta = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(title_row),
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(right_meta),
        IntakeLabel::MastheadDesignationBadge,
        Text::new("FORM CVR-02 // SUBJECT: Auto (Chamber) // OFFLINE LOCAL SESSION"),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
    if is_openxr {
        spawn_kiosk_button_tagged(
            commands,
            right_meta,
            IntakeButtonAction::RecenterClipboard,
            None,
            "Re-Center",
        );
    }
    spawn_kiosk_button_tagged(
        commands,
        right_meta,
        IntakeButtonAction::ScrollSettingsUp,
        None,
        "Scroll Up",
    );
    spawn_kiosk_button_tagged(
        commands,
        right_meta,
        IntakeButtonAction::ScrollSettingsDown,
        None,
        "Scroll Down",
    );

    let rail = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(header),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(5.0),
                ..Default::default()
            },
        ))
        .id();

    for step in ReceptionStep::ALL {
        let is_first = step == ReceptionStep::Welcome;
        let bg = if is_first {
            KIOSK_ACCENT_TEAL
        } else {
            KIOSK_PILL_LOCKED_BG
        };
        let fg = if is_first {
            Color::WHITE
        } else {
            KIOSK_INK_MUTED
        };
        let border = if is_first {
            KIOSK_ACCENT_TEAL
        } else {
            KIOSK_RULE_BORDER
        };
        let prefix = if is_first { "[>]" } else { "[ ]" };
        let pill = commands
            .spawn((
                IntakeLobbyEntity,
                ReceptionStepRailPill(step),
                ChildOf(rail),
                Button,
                IntakeButtonAction::WizardJumpStep(step.index()),
                IntakeButtonBaseColor(bg),
                Node {
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(7.5)),
                    min_height: Val::Px(34.0),
                    border: UiRect::all(Val::Px(1.2)),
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
            ChildOf(pill),
            IntakeLabel::WizardStepPill(step.index()),
            Text::new(format!("{prefix} {}", step.short_label())),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..Default::default()
            },
            TextColor(fg),
        ));
    }

    // --- 2. CENTRAL SCROLLABLE WIZARD STAGE ---
    let scroll_pane = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(shell),
            IntakeScrollPane::Settings,
            ScrollPosition::default(),
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_shrink: 1.0,
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_CARD_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();

    let stage = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(scroll_pane),
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                ..Default::default()
            },
        ))
        .id();

    for step in ReceptionStep::ALL {
        let initial_display = if step == ReceptionStep::Welcome {
            Display::Flex
        } else {
            Display::None
        };
        let initial_vis = if step == ReceptionStep::Welcome {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        let step_container = commands
            .spawn((
                IntakeLobbyEntity,
                ReceptionStepBody(step),
                ChildOf(stage),
                initial_vis,
                Node {
                    width: Val::Percent(100.0),
                    display: initial_display,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    ..Default::default()
                },
            ))
            .id();

        match step {
            ReceptionStep::Welcome => step_welcome::spawn_step_welcome(commands, step_container),
            ReceptionStep::Media => step_media::spawn_step_media(commands, step_container),
            ReceptionStep::Chamber => step_chamber::spawn_step_chamber(commands, step_container),
            ReceptionStep::ChairFit => step_fit::spawn_step_fit(commands, step_container),
            ReceptionStep::ModulesAndGear => {
                step_modules::spawn_step_modules(commands, step_container)
            }
            ReceptionStep::SignOff => step_consent::spawn_step_consent(commands, step_container),
        }
    }

    // --- 3. PERSISTENT SAFEWORD NOTICE & BACK/CONTINUE FOOTER ---
    let footer = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(shell),
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                row_gap: Val::Px(6.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_CARD_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();

    let safeword_bar = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(footer),
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(1.0)),
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
            BackgroundColor(KIOSK_SAFEWORD_BG),
            BorderColor::all(KIOSK_SAFEWORD_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(safeword_bar),
        IntakeLabel::SafewordSummary,
        Text::new(
            "SAFEWORD ACTIVE: Both Menu + Triggers (600ms), [Shift+Backspace], Double-Tap [Bksp]/[Esc], or Top-Right Button.",
        ),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));

    let nav_row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(footer),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..Default::default()
            },
        ))
        .id();

    // <- Back (starts hidden on Step 1)
    let back_btn = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionNavBackButton,
            ChildOf(nav_row),
            Visibility::Hidden,
            Button,
            IntakeButtonAction::WizardBack,
            IntakeButtonBaseColor(KIOSK_FIELD_BG),
            Node {
                display: Display::None,
                padding: UiRect::axes(Val::Px(18.0), Val::Px(10.5)),
                min_height: Val::Px(42.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.2)),
                flex_shrink: 0.0,
                ..Default::default()
            },
            BackgroundColor(KIOSK_FIELD_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(back_btn),
        IntakeLabel::WizardBackLabel,
        Text::new("<- Back"),
        TextFont {
            font_size: FontSize::Px(15.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));

    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(nav_row),
        IntakeLabel::StatusLine,
        Text::new("Welcome to Reception Check-In. Review your designation and click Continue."),
        TextFont {
            font_size: FontSize::Px(13.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));

    // Continue -> (hidden only on Step 6 where Consent Sign-Off button sits)
    let next_btn = commands
        .spawn((
            IntakeLobbyEntity,
            ReceptionNavNextButton,
            ChildOf(nav_row),
            Visibility::Inherited,
            Button,
            IntakeButtonAction::WizardNext,
            IntakeButtonBaseColor(KIOSK_ACCENT_TEAL),
            Node {
                display: Display::Flex,
                padding: UiRect::axes(Val::Px(20.0), Val::Px(10.5)),
                min_height: Val::Px(42.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.5)),
                flex_shrink: 0.0,
                ..Default::default()
            },
            BackgroundColor(KIOSK_ACCENT_TEAL),
            BorderColor::all(KIOSK_INK_PRIMARY),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(next_btn),
        IntakeLabel::WizardNextLabel,
        Text::new("Continue ->"),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
}

pub fn spawn_kiosk_heading(commands: &mut Commands, parent: Entity, title: &str, subtitle: &str) {
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(parent),
        Text::new(title),
        TextFont {
            font_size: FontSize::Px(18.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(parent),
        Text::new(subtitle),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
}

pub fn spawn_kiosk_card(commands: &mut Commands, parent: Entity, title: &str) -> Entity {
    let card = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_PAPER_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(card),
        Text::new(title),
        TextFont {
            font_size: FontSize::Px(15.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_PRIMARY),
    ));
    card
}

pub fn spawn_kiosk_field_row(commands: &mut Commands, parent: Entity, label: &str) -> Entity {
    let row = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(10.0),
                row_gap: Val::Px(6.0),
                ..Default::default()
            },
        ))
        .id();
    commands.spawn((
        IntakeLobbyEntity,
        ChildOf(row),
        Node {
            min_width: Val::Px(156.0),
            ..Default::default()
        },
        Text::new(label),
        TextFont {
            font_size: FontSize::Px(14.5),
            ..Default::default()
        },
        TextColor(KIOSK_INK_MUTED),
    ));
    row
}

pub fn spawn_kiosk_button_tagged(
    commands: &mut Commands,
    parent: Entity,
    action: IntakeButtonAction,
    label_tag: Option<IntakeLabel>,
    text: &str,
) {
    let btn = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Button,
            action,
            IntakeButtonBaseColor(KIOSK_FIELD_BG),
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(9.5)),
                min_height: Val::Px(38.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..Default::default()
            },
            BackgroundColor(KIOSK_FIELD_BG),
            BorderColor::all(KIOSK_RULE_BORDER),
        ))
        .id();
    let txt = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(btn),
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(15.0),
                ..Default::default()
            },
            TextColor(KIOSK_INK_PRIMARY),
        ))
        .id();
    if let Some(tag) = label_tag {
        commands.entity(txt).insert(tag);
    }
}

pub fn spawn_kiosk_action_button(
    commands: &mut Commands,
    parent: Entity,
    action: IntakeButtonAction,
    label_tag: Option<IntakeLabel>,
    text: &str,
    bg: Color,
) {
    let btn = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Button,
            action,
            IntakeButtonBaseColor(bg),
            Node {
                padding: UiRect::axes(Val::Px(18.0), Val::Px(11.0)),
                min_height: Val::Px(42.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.2)),
                ..Default::default()
            },
            BackgroundColor(bg),
            BorderColor::all(KIOSK_INK_PRIMARY),
        ))
        .id();
    let txt = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(btn),
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(16.0),
                ..Default::default()
            },
            TextColor(Color::WHITE),
        ))
        .id();
    if let Some(tag) = label_tag {
        commands.entity(txt).insert(tag);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_kiosk_styled_button(
    commands: &mut Commands,
    parent: Entity,
    action: IntakeButtonAction,
    label_tag: Option<IntakeLabel>,
    text: &str,
    bg: Color,
    text_color: Color,
    border_color: Color,
) -> Entity {
    let btn = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Button,
            action,
            IntakeButtonBaseColor(bg),
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(9.5)),
                min_height: Val::Px(38.0),
                border: UiRect::all(Val::Px(1.2)),
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(bg),
            BorderColor::all(border_color),
        ))
        .id();
    let txt = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(btn),
            Text::new(text),
            TextFont {
                font_size: FontSize::Px(15.0),
                ..Default::default()
            },
            TextColor(text_color),
        ))
        .id();
    if let Some(tag) = label_tag {
        commands.entity(txt).insert(tag);
    }
    btn
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_kiosk_collapsible_card(
    commands: &mut Commands,
    parent: Entity,
    section: IntakeFormSection,
    toggle_action: IntakeButtonAction,
    header_label: IntakeLabel,
    initial_title: &str,
    waiver_style: bool,
) -> Entity {
    let (card_bg, border_col, header_bg, header_ink) = if waiver_style {
        (
            KIOSK_WAIVER_BG,
            KIOSK_WAIVER_BORDER,
            Color::srgb(0.945, 0.898, 0.835),
            KIOSK_INK_WARN,
        )
    } else {
        (
            KIOSK_PAPER_BG,
            KIOSK_RULE_BORDER,
            KIOSK_FIELD_BG,
            KIOSK_INK_PRIMARY,
        )
    };
    let card = commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(parent),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(card_bg),
            BorderColor::all(border_col),
        ))
        .id();

    spawn_kiosk_styled_button(
        commands,
        card,
        toggle_action,
        Some(header_label),
        initial_title,
        header_bg,
        header_ink,
        border_col,
    );

    commands
        .spawn((
            IntakeLobbyEntity,
            ChildOf(card),
            IntakeCollapsibleBody(section),
            Visibility::Hidden,
            Node {
                width: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::top(Val::Px(2.0)),
                ..Default::default()
            },
        ))
        .id()
}
