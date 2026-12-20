use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::query::{Changed, With};
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, FlexWrap, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    RequestSessionTransition, SessionState, UnreliableRealityState, format_mm_ss,
};
use comply_safety::{
    CognitiveOverloadMode, ComfortConfig, EntrainmentHeadsetConfig, EntrainmentUnlockState,
    ForcedFocusLockMode, FractionationMode, GazePunishmentMode, IntifaceConfig,
    IntifaceControlEvent, IntifaceStatusSnapshot, MindDrainMode, NodComplianceMode,
    SessionDefaults, UnreliableRealityMode,
};
use comply_xr::XrBackendMode;
use tracing::info;

use crate::visualizer::VisualizerConfig;

/// Marker for all UI entities belonging to the out-of-fiction Meta-Pause overlay.
#[derive(Component, Debug, Clone, Copy)]
pub struct PauseOverlayEntity;

/// Interactive actions exposed inside [`SessionState::PausedSafeOverlay`].
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub enum PauseOverlayAction {
    Resume,
    CycleVisualizer,
    CycleVisualizerPalette,
    DisablePhoticHeadset,
    TogglePhoticPeripheralBlock,
    CyclePhoticVisorStyle,
    PhoticBrightnessDown,
    PhoticBrightnessUp,
    DisableFocusLock,
    DisableGazePunishment,
    DisableMindDrain,
    DisableFractionation,
    DisableNodCompliance,
    DisableCognitiveOverload,
    DisableAllOptInModes,
    ToggleElasticRestraintHaptics,
    ToggleExternalHapticsMute,
    CycleVrMirrorMode,
    BeginAftercareAwakening,
    AbortToLobby,
}

/// Consolidated dynamic label tag for Pause Overlay buttons (replaces 9 disjoint marker queries).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum PauseLabel {
    ExternalHaptics,
    ElasticRestraintHaptics,
    VrMirrorMode,
    Visualizer,
    VisualizerPalette,
    PhoticStatus,
    PhoticSeal,
    PhoticVisorStyle,
    FocusLock,
    GazePunishment,
    MindDrain,
    Fractionation,
    NodCompliance,
    CognitiveOverload,
}

pub fn enter_pause_overlay(
    mut commands: Commands,
    reality: Option<Res<UnreliableRealityState>>,
    backend: Option<Res<XrBackendMode>>,
) {
    let backdrop = commands
        .spawn((
            PauseOverlayEntity,
            GlobalZIndex(100),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.05, 0.06, 0.08, 0.55)),
        ))
        .id();

    let card = commands
        .spawn((
            PauseOverlayEntity,
            ChildOf(backdrop),
            Node {
                width: Val::Px(640.0),
                max_width: Val::Percent(94.0),
                padding: UiRect::all(Val::Px(24.0)),
                row_gap: Val::Px(14.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.98, 0.98, 0.99, 0.97)),
            BorderColor::all(Color::srgb(0.24, 0.28, 0.34)),
        ))
        .id();

    commands.spawn((
        PauseOverlayEntity,
        ChildOf(card),
        Text::new("PAUSED — META-SAFETY OVERLAY"),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.10, 0.12, 0.16)),
    ));

    let true_time = reality
        .as_deref()
        .map(|r| format_mm_ss(r.true_elapsed_secs))
        .unwrap_or_else(|| "00:00".to_string());
    commands.spawn((
        PauseOverlayEntity,
        ChildOf(card),
        Text::new(format!(
            "Session playback is paused. True Elapsed Time: {true_time} (out-of-fiction ground truth). Resume when ready, or return safely to the Intake Lobby."
        )),
        TextFont {
            font_size: FontSize::Px(15.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.25, 0.29, 0.34)),
    ));

    let vis_row = commands
        .spawn((
            PauseOverlayEntity,
            ChildOf(card),
            Node {
                column_gap: Val::Px(10.0),
                row_gap: Val::Px(8.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    spawn_pause_button(
        &mut commands,
        vis_row,
        PauseOverlayAction::CycleVisualizer,
        "Visualizer: Logarithmic Spiral",
        Color::srgb(0.20, 0.30, 0.42),
        Some(PauseLabel::Visualizer),
    );
    spawn_pause_button(
        &mut commands,
        vis_row,
        PauseOverlayAction::CycleVisualizerPalette,
        "Palette: Clinical Cyan",
        Color::srgb(0.24, 0.26, 0.42),
        Some(PauseLabel::VisualizerPalette),
    );

    let photic_row = commands
        .spawn((
            PauseOverlayEntity,
            ChildOf(card),
            Node {
                column_gap: Val::Px(8.0),
                row_gap: Val::Px(6.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisablePhoticHeadset,
        "Flashing Headset: Locked",
        Color::srgb(0.54, 0.20, 0.22),
        Some(PauseLabel::PhoticStatus),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::TogglePhoticPeripheralBlock,
        "Visor Seal: Full Block",
        Color::srgb(0.24, 0.30, 0.40),
        Some(PauseLabel::PhoticSeal),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::CyclePhoticVisorStyle,
        "Visor Style: Clinical Visor",
        Color::srgb(0.24, 0.30, 0.40),
        Some(PauseLabel::PhoticVisorStyle),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::PhoticBrightnessDown,
        "Visor Bri -",
        Color::srgb(0.28, 0.26, 0.34),
        None,
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::PhoticBrightnessUp,
        "Visor Bri +",
        Color::srgb(0.28, 0.26, 0.34),
        None,
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableFocusLock,
        "Focus Lock: Off",
        Color::srgb(0.24, 0.34, 0.42),
        Some(PauseLabel::FocusLock),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableGazePunishment,
        "Gaze Enforcement: Off",
        Color::srgb(0.36, 0.28, 0.36),
        Some(PauseLabel::GazePunishment),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableMindDrain,
        "Mind Drain: Off",
        Color::srgb(0.32, 0.24, 0.42),
        Some(PauseLabel::MindDrain),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableFractionation,
        "Fractionation: Off",
        Color::srgb(0.22, 0.30, 0.44),
        Some(PauseLabel::Fractionation),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableNodCompliance,
        "Nod Prompts: Off",
        Color::srgb(0.20, 0.34, 0.36),
        Some(PauseLabel::NodCompliance),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableCognitiveOverload,
        "Split-Mind: Off",
        Color::srgb(0.28, 0.22, 0.40),
        Some(PauseLabel::CognitiveOverload),
    );
    spawn_pause_button(
        &mut commands,
        photic_row,
        PauseOverlayAction::DisableAllOptInModes,
        "Disable All Opt-In Modes",
        Color::srgb(0.46, 0.22, 0.26),
        None,
    );

    let row = commands
        .spawn((
            PauseOverlayEntity,
            ChildOf(card),
            Node {
                column_gap: Val::Px(12.0),
                row_gap: Val::Px(8.0),
                margin: UiRect::top(Val::Px(6.0)),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    spawn_pause_button(
        &mut commands,
        row,
        PauseOverlayAction::Resume,
        "Resume [Space]",
        Color::srgb(0.18, 0.38, 0.58),
        None,
    );
    spawn_pause_button(
        &mut commands,
        row,
        PauseOverlayAction::ToggleElasticRestraintHaptics,
        "Elastic Pull Haptics: On",
        Color::srgb(0.22, 0.34, 0.42),
        Some(PauseLabel::ElasticRestraintHaptics),
    );
    spawn_pause_button(
        &mut commands,
        row,
        PauseOverlayAction::ToggleExternalHapticsMute,
        "Mute External Haptics",
        Color::srgb(0.32, 0.24, 0.44),
        Some(PauseLabel::ExternalHaptics),
    );
    if backend
        .as_deref()
        .is_some_and(|b| *b == XrBackendMode::OpenXr)
    {
        spawn_pause_button(
            &mut commands,
            row,
            PauseOverlayAction::CycleVrMirrorMode,
            "VR Mirror: Left Eye [F8]",
            Color::srgb(0.18, 0.36, 0.42),
            Some(PauseLabel::VrMirrorMode),
        );
    }
    spawn_pause_button(
        &mut commands,
        row,
        PauseOverlayAction::BeginAftercareAwakening,
        "Begin Aftercare Awakening",
        Color::srgb(0.24, 0.36, 0.32),
        None,
    );
    spawn_pause_button(
        &mut commands,
        row,
        PauseOverlayAction::AbortToLobby,
        "Return to Lobby [L]",
        Color::srgb(0.35, 0.38, 0.42),
        None,
    );

    info!(target: "comply::visuals", "Opened PausedSafeOverlay");
}

fn spawn_pause_button(
    commands: &mut Commands,
    parent: Entity,
    action: PauseOverlayAction,
    label: &str,
    bg: Color,
    tag: Option<PauseLabel>,
) {
    let btn = commands
        .spawn((
            PauseOverlayEntity,
            ChildOf(parent),
            Button,
            action,
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(bg),
        ))
        .id();

    let mut txt = commands.spawn((
        PauseOverlayEntity,
        ChildOf(btn),
        Text::new(label),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
    if let Some(label_tag) = tag {
        txt.insert(label_tag);
    }
}

fn pause_button_color(action: PauseOverlayAction, hovered: bool) -> Color {
    match (action, hovered) {
        (PauseOverlayAction::Resume, true) => Color::srgb(0.24, 0.48, 0.70),
        (PauseOverlayAction::Resume, false) => Color::srgb(0.18, 0.38, 0.58),
        (PauseOverlayAction::CycleVisualizer, true) => Color::srgb(0.28, 0.40, 0.56),
        (PauseOverlayAction::CycleVisualizer, false) => Color::srgb(0.20, 0.30, 0.42),
        (PauseOverlayAction::CycleVisualizerPalette, true) => Color::srgb(0.32, 0.34, 0.56),
        (PauseOverlayAction::CycleVisualizerPalette, false) => Color::srgb(0.24, 0.26, 0.42),
        (PauseOverlayAction::DisablePhoticHeadset, true) => Color::srgb(0.68, 0.24, 0.26),
        (PauseOverlayAction::DisablePhoticHeadset, false) => Color::srgb(0.54, 0.20, 0.22),
        (PauseOverlayAction::TogglePhoticPeripheralBlock, true) => Color::srgb(0.32, 0.40, 0.54),
        (PauseOverlayAction::TogglePhoticPeripheralBlock, false) => Color::srgb(0.24, 0.30, 0.40),
        (PauseOverlayAction::CyclePhoticVisorStyle, true) => Color::srgb(0.32, 0.40, 0.54),
        (PauseOverlayAction::CyclePhoticVisorStyle, false) => Color::srgb(0.24, 0.30, 0.40),
        (
            PauseOverlayAction::PhoticBrightnessDown | PauseOverlayAction::PhoticBrightnessUp,
            true,
        ) => Color::srgb(0.38, 0.35, 0.46),
        (
            PauseOverlayAction::PhoticBrightnessDown | PauseOverlayAction::PhoticBrightnessUp,
            false,
        ) => Color::srgb(0.28, 0.26, 0.34),
        (PauseOverlayAction::DisableFocusLock, true) => Color::srgb(0.32, 0.44, 0.56),
        (PauseOverlayAction::DisableFocusLock, false) => Color::srgb(0.24, 0.34, 0.42),
        (PauseOverlayAction::DisableGazePunishment, true) => Color::srgb(0.48, 0.36, 0.48),
        (PauseOverlayAction::DisableGazePunishment, false) => Color::srgb(0.36, 0.28, 0.36),
        (PauseOverlayAction::DisableMindDrain, true) => Color::srgb(0.42, 0.32, 0.56),
        (PauseOverlayAction::DisableMindDrain, false) => Color::srgb(0.32, 0.24, 0.42),
        (PauseOverlayAction::DisableFractionation, true) => Color::srgb(0.30, 0.40, 0.58),
        (PauseOverlayAction::DisableFractionation, false) => Color::srgb(0.22, 0.30, 0.44),
        (PauseOverlayAction::DisableNodCompliance, true) => Color::srgb(0.28, 0.46, 0.48),
        (PauseOverlayAction::DisableNodCompliance, false) => Color::srgb(0.20, 0.34, 0.36),
        (PauseOverlayAction::DisableCognitiveOverload, true) => Color::srgb(0.38, 0.30, 0.54),
        (PauseOverlayAction::DisableCognitiveOverload, false) => Color::srgb(0.28, 0.22, 0.40),
        (PauseOverlayAction::DisableAllOptInModes, true) => Color::srgb(0.58, 0.28, 0.32),
        (PauseOverlayAction::DisableAllOptInModes, false) => Color::srgb(0.46, 0.22, 0.26),
        (PauseOverlayAction::ToggleElasticRestraintHaptics, true) => Color::srgb(0.30, 0.46, 0.56),
        (PauseOverlayAction::ToggleElasticRestraintHaptics, false) => Color::srgb(0.22, 0.34, 0.42),
        (PauseOverlayAction::ToggleExternalHapticsMute, true) => Color::srgb(0.42, 0.30, 0.56),
        (PauseOverlayAction::ToggleExternalHapticsMute, false) => Color::srgb(0.32, 0.24, 0.44),
        (PauseOverlayAction::CycleVrMirrorMode, true) => Color::srgb(0.24, 0.48, 0.54),
        (PauseOverlayAction::CycleVrMirrorMode, false) => Color::srgb(0.18, 0.36, 0.42),
        (PauseOverlayAction::BeginAftercareAwakening, true) => Color::srgb(0.32, 0.48, 0.42),
        (PauseOverlayAction::BeginAftercareAwakening, false) => Color::srgb(0.24, 0.36, 0.32),
        (PauseOverlayAction::AbortToLobby, true) => Color::srgb(0.45, 0.49, 0.54),
        (PauseOverlayAction::AbortToLobby, false) => Color::srgb(0.35, 0.38, 0.42),
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn handle_pause_overlay_interactions(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    intiface_cfg: Option<Res<IntifaceConfig>>,
    intiface_status: Option<Res<IntifaceStatusSnapshot>>,
    mut visualizer: Option<ResMut<VisualizerConfig>>,
    mut session_defaults: Option<ResMut<SessionDefaults>>,
    mut interactions: Query<
        (&Interaction, &PauseOverlayAction, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut labels: Query<(&PauseLabel, &mut Text)>,
    mut transitions: MessageWriter<RequestSessionTransition>,
    mut intiface_ctrl: Option<MessageWriter<IntifaceControlEvent>>,
) {
    let intiface_enabled = intiface_cfg.as_deref().is_some_and(|c| c.enabled);

    for (interaction, action, mut bg) in &mut interactions {
        match *interaction {
            Interaction::Pressed => match action {
                PauseOverlayAction::Resume => {
                    transitions.write(RequestSessionTransition::to(
                        SessionState::ConditioningActive,
                    ));
                }
                PauseOverlayAction::CycleVisualizer => {
                    if let Some(vis) = visualizer.as_deref_mut() {
                        vis.mode = vis.mode.next();
                        if let Some(defaults) = session_defaults.as_deref_mut() {
                            defaults.visualizer_mode = vis.mode.slug().to_string();
                        }
                        info!(
                            target: "comply::visuals",
                            visualizer = vis.mode.label(),
                            "Switched audio visualizer from PausedSafeOverlay"
                        );
                    }
                }
                PauseOverlayAction::CycleVisualizerPalette => {
                    if let Some(vis) = visualizer.as_deref_mut() {
                        vis.cycle_palette();
                        if let Some(defaults) = session_defaults.as_deref_mut() {
                            defaults.visualizer_palette = vis.palette.slug().to_string();
                        }
                        info!(
                            target: "comply::visuals",
                            palette = vis.palette.label(),
                            "Switched audio visualizer palette from PausedSafeOverlay"
                        );
                    }
                }
                PauseOverlayAction::DisablePhoticHeadset
                | PauseOverlayAction::TogglePhoticPeripheralBlock
                | PauseOverlayAction::CyclePhoticVisorStyle
                | PauseOverlayAction::PhoticBrightnessDown
                | PauseOverlayAction::PhoticBrightnessUp
                | PauseOverlayAction::DisableFocusLock
                | PauseOverlayAction::DisableGazePunishment
                | PauseOverlayAction::DisableMindDrain
                | PauseOverlayAction::DisableFractionation
                | PauseOverlayAction::DisableNodCompliance
                | PauseOverlayAction::DisableCognitiveOverload
                | PauseOverlayAction::DisableAllOptInModes
                | PauseOverlayAction::ToggleElasticRestraintHaptics
                | PauseOverlayAction::CycleVrMirrorMode => {
                    // Handled by `handle_pause_photic_controls`.
                }
                PauseOverlayAction::ToggleExternalHapticsMute => {
                    if intiface_enabled && let Some(writer) = intiface_ctrl.as_mut() {
                        writer.write(IntifaceControlEvent::ToggleSessionMute);
                    }
                }
                PauseOverlayAction::BeginAftercareAwakening => {
                    transitions.write(RequestSessionTransition::to(
                        SessionState::AwakeningSequence,
                    ));
                }
                PauseOverlayAction::AbortToLobby => {
                    transitions.write(RequestSessionTransition::to(SessionState::IntakeLobby));
                }
            },
            Interaction::Hovered => {
                *bg = BackgroundColor(pause_button_color(*action, true));
            }
            Interaction::None => {
                *bg = BackgroundColor(pause_button_color(*action, false));
            }
        }
    }

    let muted = intiface_status
        .as_deref()
        .is_some_and(|s| s.muted_for_session);

    for (tag, mut text) in &mut labels {
        match tag {
            PauseLabel::Visualizer => {
                if let Some(vis) = visualizer.as_deref() {
                    let desired = format!("Visualizer: {}", vis.mode.label());
                    if text.0 != desired {
                        text.0 = desired;
                    }
                }
            }
            PauseLabel::VisualizerPalette => {
                if let Some(vis) = visualizer.as_deref() {
                    let desired = format!("Palette: {}", vis.palette.label());
                    if text.0 != desired {
                        text.0 = desired;
                    }
                }
            }
            PauseLabel::ExternalHaptics => {
                let desired = if !intiface_enabled {
                    "External Haptics: Off"
                } else if muted {
                    "Unmute External Haptics"
                } else {
                    "Mute External Haptics"
                };
                if text.0 != desired {
                    text.0 = desired.to_string();
                }
            }
            _ => {}
        }
    }

    if let Some(keys) = keys
        && keys.just_pressed(KeyCode::KeyL)
    {
        transitions.write(RequestSessionTransition::to(SessionState::IntakeLobby));
    }
}

/// Instant one-click kill switches for opt-in sensory modes inside `SessionState::PausedSafeOverlay`.
#[allow(clippy::too_many_arguments)]
pub fn handle_pause_photic_controls(
    mut photic_cfg: Option<ResMut<EntrainmentHeadsetConfig>>,
    photic_unlock: Option<Res<EntrainmentUnlockState>>,
    mut session_defaults: Option<ResMut<SessionDefaults>>,
    mut comfort: Option<ResMut<ComfortConfig>>,
    interactions: Query<(&Interaction, &PauseOverlayAction), Changed<Interaction>>,
    mut labels: Query<(&PauseLabel, &mut Text)>,
) {
    let unlocked = photic_unlock
        .as_deref()
        .is_some_and(|u| u.unlocked_for_session);

    for (interaction, action) in &interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            PauseOverlayAction::DisablePhoticHeadset => {
                if let Some(cfg) = photic_cfg.as_deref_mut()
                    && cfg.enabled
                {
                    cfg.enabled = false;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Flashing Entrainment Headset via PausedSafeOverlay kill switch"
                    );
                }
            }
            PauseOverlayAction::TogglePhoticPeripheralBlock => {
                if unlocked && let Some(cfg) = photic_cfg.as_deref_mut() {
                    cfg.block_peripheral_vision = !cfg.block_peripheral_vision;
                    info!(
                        target: "comply::visuals",
                        blocked = cfg.block_peripheral_vision,
                        "Toggled Entrainment Headset peripheral light-seal via PausedSafeOverlay"
                    );
                }
            }
            PauseOverlayAction::CyclePhoticVisorStyle => {
                if unlocked && let Some(cfg) = photic_cfg.as_deref_mut() {
                    cfg.visor_style = cfg.visor_style.next();
                    info!(
                        target: "comply::visuals",
                        style = cfg.visor_style.label(),
                        "Cycled Entrainment Visor style via PausedSafeOverlay"
                    );
                }
            }
            PauseOverlayAction::PhoticBrightnessDown => {
                if unlocked && let Some(cfg) = photic_cfg.as_deref_mut() {
                    cfg.step_brightness(-0.05);
                }
            }
            PauseOverlayAction::PhoticBrightnessUp => {
                if unlocked && let Some(cfg) = photic_cfg.as_deref_mut() {
                    cfg.step_brightness(0.05);
                }
            }
            PauseOverlayAction::DisableFocusLock => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && defaults.focus_lock.is_active()
                {
                    defaults.focus_lock = ForcedFocusLockMode::Off;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Forced Focus Lock via PausedSafeOverlay toggle"
                    );
                }
            }
            PauseOverlayAction::DisableGazePunishment => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && (defaults.gaze_punishment.is_enabled() || defaults.pause_media_on_look_away)
                {
                    defaults.gaze_punishment = GazePunishmentMode::Off;
                    defaults.pause_media_on_look_away = false;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Gaze Enforcement via PausedSafeOverlay kill switch"
                    );
                }
            }
            PauseOverlayAction::DisableMindDrain => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && defaults.mind_drain.is_active()
                {
                    defaults.mind_drain = MindDrainMode::Off;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Mind-Drain / Identity Overwrite via PausedSafeOverlay toggle"
                    );
                }
            }
            PauseOverlayAction::DisableFractionation => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && defaults.fractionation.is_active()
                {
                    defaults.fractionation = FractionationMode::Off;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Fractionation Engine via PausedSafeOverlay toggle"
                    );
                }
            }
            PauseOverlayAction::DisableNodCompliance => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && defaults.nod_compliance.is_active()
                {
                    defaults.nod_compliance = NodComplianceMode::Off;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Physical Nod-to-Confirm Prompts via PausedSafeOverlay toggle"
                    );
                }
            }
            PauseOverlayAction::DisableCognitiveOverload => {
                if let Some(defaults) = session_defaults.as_deref_mut()
                    && defaults.cognitive_overload.is_active()
                {
                    defaults.cognitive_overload = CognitiveOverloadMode::Off;
                    info!(
                        target: "comply::visuals",
                        "Disabled opt-in Split-Mind Cognitive Overload via PausedSafeOverlay toggle"
                    );
                }
            }
            PauseOverlayAction::DisableAllOptInModes => {
                if let Some(cfg) = photic_cfg.as_deref_mut() {
                    cfg.enabled = false;
                }
                if let Some(defaults) = session_defaults.as_deref_mut() {
                    defaults.unreliable_reality = UnreliableRealityMode::Off;
                    defaults.focus_lock = ForcedFocusLockMode::Off;
                    defaults.gaze_punishment = GazePunishmentMode::Off;
                    defaults.pause_media_on_look_away = false;
                    defaults.mind_drain = MindDrainMode::Off;
                    defaults.fractionation = FractionationMode::Off;
                    defaults.nod_compliance = NodComplianceMode::Off;
                    defaults.cognitive_overload = CognitiveOverloadMode::Off;
                }
                info!(
                    target: "comply::visuals",
                    "Disabled all opt-in sensory/conditioning modes via PausedSafeOverlay"
                );
            }
            PauseOverlayAction::ToggleElasticRestraintHaptics => {
                if let Some(c) = comfort.as_deref_mut() {
                    c.enable_elastic_restraint_haptics = !c.enable_elastic_restraint_haptics;
                    info!(
                        target: "comply::visuals",
                        enabled = c.enable_elastic_restraint_haptics,
                        "Toggled elastic restraint controller haptics via PausedSafeOverlay"
                    );
                }
            }
            PauseOverlayAction::CycleVrMirrorMode => {
                if let Some(c) = comfort.as_deref_mut() {
                    c.vr_mirror_mode = c.vr_mirror_mode.next();
                    info!(
                        target: "comply::visuals",
                        mode = c.vr_mirror_mode.label(),
                        "Cycled OpenXR VR desktop mirror mode via PausedSafeOverlay"
                    );
                }
            }
            _ => {}
        }
    }

    for (tag, mut text) in &mut labels {
        let desired = match tag {
            PauseLabel::PhoticStatus => match photic_cfg.as_deref() {
                Some(cfg) if unlocked && cfg.enabled => format!(
                    "Disable Flashing Headset ({}%)",
                    (cfg.clamped_brightness() * 100.0).round() as u32
                ),
                Some(_) if unlocked => "Flashing Headset: Off".to_string(),
                _ => "Flashing Headset: Locked".to_string(),
            },
            PauseLabel::PhoticSeal => match photic_cfg.as_deref() {
                Some(cfg) if unlocked && cfg.block_peripheral_vision => {
                    "Visor Seal: Full Block".to_string()
                }
                Some(_) if unlocked => "Visor Seal: Open Frame".to_string(),
                _ => "Visor Seal: Locked".to_string(),
            },
            PauseLabel::PhoticVisorStyle => match photic_cfg.as_deref() {
                Some(cfg) if unlocked => format!("Visor Style: {}", cfg.visor_style.label()),
                _ => "Visor Style: Locked".to_string(),
            },
            PauseLabel::FocusLock => match session_defaults.as_deref() {
                Some(d) if d.focus_lock.is_active() => {
                    format!("Disable Focus Lock ({})", d.focus_lock.label())
                }
                _ => "Focus Lock: Off".to_string(),
            },
            PauseLabel::GazePunishment => match session_defaults.as_deref() {
                Some(d) if d.gaze_punishment.is_enabled() => {
                    format!("Disable Gaze Enforcement ({})", d.gaze_punishment.label())
                }
                _ => "Gaze Enforcement: Off".to_string(),
            },
            PauseLabel::MindDrain => match session_defaults.as_deref() {
                Some(d) if d.mind_drain.is_active() => {
                    format!("Disable Mind Drain ({})", d.mind_drain.label())
                }
                _ => "Mind Drain: Off".to_string(),
            },
            PauseLabel::Fractionation => match session_defaults.as_deref() {
                Some(d) if d.fractionation.is_active() => {
                    format!("Disable Fractionation ({})", d.fractionation.label())
                }
                _ => "Fractionation: Off".to_string(),
            },
            PauseLabel::NodCompliance => match session_defaults.as_deref() {
                Some(d) if d.nod_compliance.is_active() => {
                    format!("Disable Nod Prompts ({})", d.nod_compliance.label())
                }
                _ => "Nod Prompts: Off".to_string(),
            },
            PauseLabel::CognitiveOverload => match session_defaults.as_deref() {
                Some(d) if d.cognitive_overload.is_active() => {
                    format!("Disable Split-Mind ({})", d.cognitive_overload.label())
                }
                _ => "Split-Mind: Off".to_string(),
            },
            PauseLabel::ElasticRestraintHaptics => match comfort.as_deref() {
                Some(c) if c.enable_elastic_restraint_haptics => {
                    "Elastic Pull Haptics: On".to_string()
                }
                _ => "Elastic Pull Haptics: Off".to_string(),
            },
            PauseLabel::VrMirrorMode => match comfort.as_deref() {
                Some(c) => format!("VR Mirror: {} [F8]", c.vr_mirror_mode.label()),
                None => "VR Mirror: Left Eye [F8]".to_string(),
            },
            _ => continue,
        };
        if text.0 != desired {
            text.0 = desired;
        }
    }
}

pub fn exit_pause_overlay(
    mut commands: Commands,
    entities: Query<Entity, With<PauseOverlayEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }

    info!(target: "comply::visuals", "Closed PausedSafeOverlay");
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use comply_safety::EntrainmentVisorStyle;

    #[test]
    fn pause_overlay_cycles_photic_visor_style_only_when_unlocked() {
        let mut app = App::new();
        app.init_resource::<EntrainmentHeadsetConfig>()
            .init_resource::<EntrainmentUnlockState>()
            .init_resource::<SessionDefaults>()
            .init_resource::<ComfortConfig>()
            .add_systems(Update, handle_pause_photic_controls);

        let btn = app
            .world_mut()
            .spawn((PauseOverlayAction::CyclePhoticVisorStyle, Interaction::None))
            .id();
        let lbl = app
            .world_mut()
            .spawn((PauseLabel::PhoticVisorStyle, Text::new("")))
            .id();
        app.update();
        assert_eq!(
            app.world().entity(lbl).get::<Text>().unwrap().0,
            "Visor Style: Locked"
        );

        // While locked, clicking CyclePhoticVisorStyle does not mutate visor_style.
        *app.world_mut()
            .entity_mut(btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world()
                .resource::<EntrainmentHeadsetConfig>()
                .visor_style,
            EntrainmentVisorStyle::ClinicalVisor
        );

        // Once unlocked, clicking cycles ClinicalVisor -> GasMaskRespirator -> ClinicalVisor.
        app.world_mut()
            .resource_mut::<EntrainmentUnlockState>()
            .unlocked_for_session = true;
        *app.world_mut()
            .entity_mut(btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::None;
        app.update();
        assert_eq!(
            app.world().entity(lbl).get::<Text>().unwrap().0,
            "Visor Style: Clinical Visor"
        );

        *app.world_mut()
            .entity_mut(btn)
            .get_mut::<Interaction>()
            .unwrap() = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world()
                .resource::<EntrainmentHeadsetConfig>()
                .visor_style,
            EntrainmentVisorStyle::GasMaskRespirator
        );
        assert_eq!(
            app.world().entity(lbl).get::<Text>().unwrap().0,
            "Visor Style: Gas Mask"
        );
    }
}
