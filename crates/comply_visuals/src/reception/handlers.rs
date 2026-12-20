use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::query::{Changed, With};
use bevy::ecs::system::{ParamSet, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::text::TextColor;
use bevy::ui::widget::Text;
use bevy::ui::{BackgroundColor, BorderColor, Display, Interaction, Node, ScrollPosition};
use comply_director::{BUILTIN_ENVIRONMENTS, MantraBankPreset, UserMantraBank};
use comply_dsp::{ChamberAmbienceConfig, ChamberSfxEvent, ChamberSfxKind, MicBreathSyncConfig};
use comply_safety::{
    CognitiveOverloadMode, ComfortConfig, ConditioningMode, EndBehavior, EntrainmentHeadsetConfig,
    EntrainmentUnlockState, ForcedFocusLockMode, FractionationMode, GazePunishmentMode,
    IntifaceConfig, MindDrainMode, NodComplianceMode, PhotosensitivityTier, PostureMode,
    SafetyConfig, SessionDefaults, UnreliableRealityMode,
};
use comply_xr::PostureCalibration;

use crate::file_browser::{LocalFileBrowserState, is_supported_video_filename};
use crate::reception::layout::{
    KIOSK_ACCENT_TEAL, KIOSK_ACCENT_TEAL_SOFT, KIOSK_FIELD_BG, KIOSK_INK_MUTED, KIOSK_INK_OK,
    KIOSK_INK_PRIMARY, KIOSK_INK_WARN, KIOSK_PAPER_BG, KIOSK_PILL_DONE_BG, KIOSK_PILL_LOCKED_BG,
    KIOSK_RULE_BORDER,
};
use crate::reception::state::{
    MediaSourceChoice, ModulesTab, ReceptionChamberCard, ReceptionLocalMediaPanel,
    ReceptionMediaChoiceCard, ReceptionModulesTabButton, ReceptionModulesTabPane,
    ReceptionNavBackButton, ReceptionNavNextButton, ReceptionPainfulConsentGate, ReceptionStep,
    ReceptionStepBody, ReceptionStepRailPill, ReceptionTier3ConsentGate, ReceptionVideoFormatBlock,
    ReceptionWizardState,
};
use crate::reception::types::{
    IntakeButtonAction, IntakeButtonBaseColor, IntakeConsentState, IntakeLabel, IntakeScrollPane,
    environment_display_name, photosensitivity_tier_label,
};
use crate::restraint_models::ArmrestLayout;
use crate::video_projection::VideoProjectionConfig;
use crate::visualizer::VisualizerConfig;

/// Returns `true` when the currently selected file (native or browser ObjectURL) is a video container.
pub fn is_selected_file_video(browser: &LocalFileBrowserState) -> bool {
    if browser.selected_is_web_video {
        return true;
    }
    browser
        .selected_file
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(is_supported_video_filename)
}

/// Handles strict linear step navigation (buttons + `PgDn`/`PgUp` / `Alt+Right`/`Alt+Left`
/// shortcuts), Step 2 media source cards, Step 3 chamber grid cards, Step 5 sub-tab switching,
/// and calm `<= -16 dB` Reception step transition chimes (`FEAT-54`..`FEAT-56`).
#[allow(clippy::too_many_arguments)]
pub fn handle_reception_wizard_navigation(
    changed: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    wizard: Option<ResMut<ReceptionWizardState>>,
    mut browser: ResMut<LocalFileBrowserState>,
    mut session_defaults: ResMut<SessionDefaults>,
    mut consent: ResMut<IntakeConsentState>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
    mut scroll_panes: Query<&mut ScrollPosition, With<IntakeScrollPane>>,
) {
    let Some(mut wizard) = wizard else {
        return;
    };

    let mut step_changed = false;
    let mut tab_changed = false;
    let mut reset_scroll = false;
    for (interaction, action) in &changed {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::WizardNext => {
                if wizard.advance() {
                    step_changed = true;
                    reset_scroll = true;
                    consent.status_message = Some(format!(
                        "{}: {}",
                        wizard.current_step.short_label(),
                        wizard.current_step.heading()
                    ));
                }
            }
            IntakeButtonAction::WizardBack => {
                if wizard.go_back() {
                    step_changed = true;
                    reset_scroll = true;
                    consent.status_message = Some(format!(
                        "Returned to {} to review or revise.",
                        wizard.current_step.short_label()
                    ));
                }
            }
            IntakeButtonAction::WizardJumpStep(idx) => {
                if let Some(target) = ReceptionStep::from_index(idx) {
                    let prev = wizard.current_step;
                    if !wizard.try_jump_to(target) {
                        consent.status_message = Some(format!(
                            "Step {} is locked â€” complete the current step and click Continue -> first.",
                            target.step_number()
                        ));
                    } else if wizard.current_step != prev {
                        step_changed = true;
                        reset_scroll = true;
                        consent.status_message =
                            Some(format!("Viewing {}.", wizard.current_step.short_label()));
                    }
                }
            }
            IntakeButtonAction::WizardSelectModulesTab(idx) => {
                if let Some(tab) = ModulesTab::from_index(idx) {
                    if wizard.modules_tab != tab {
                        tab_changed = true;
                    }
                    wizard.modules_tab = tab;
                    reset_scroll = true;
                    consent.status_message = Some(match tab {
                        ModulesTab::Protocols => {
                            "Viewing Tab A: Optional Conditioning Protocols.".to_string()
                        }
                        ModulesTab::AudioAndDevices => {
                            "Viewing Tab B: Chamber Audio, Mic Sync, Intiface & Addendum A."
                                .to_string()
                        }
                    });
                }
            }
            IntakeButtonAction::WizardSelectOpenEnded => {
                wizard.media_choice = MediaSourceChoice::OpenEnded;
                browser.clear_selection();
                consent.status_message = Some(
                    "Open-Ended Mode selected (visuals, mantras & chamber synth; exit anytime via Safeword)."
                        .to_string(),
                );
            }
            IntakeButtonAction::WizardSelectLocalMedia => {
                wizard.media_choice = MediaSourceChoice::LocalFile;
                consent.status_message = Some(
                    "Select a local audio/video file (or drop onto browser window) and optional sidecar."
                        .to_string(),
                );
            }
            IntakeButtonAction::SelectEnvironment(idx) => {
                if let Some(env) = BUILTIN_ENVIRONMENTS.get(idx) {
                    session_defaults.environment = env.id.to_string();
                    consent.status_message = Some(format!(
                        "Assigned chamber: {} (reception corridor updated).",
                        env.display_name
                    ));
                }
            }
            _ => {}
        }
    }

    if let Some(k) = keys.as_deref() {
        let shift_held = k.pressed(KeyCode::ShiftLeft) || k.pressed(KeyCode::ShiftRight);
        let ctrl_held = k.pressed(KeyCode::ControlLeft) || k.pressed(KeyCode::ControlRight);
        let alt_held = k.pressed(KeyCode::AltLeft) || k.pressed(KeyCode::AltRight);
        if !shift_held && !ctrl_held {
            let next_pressed = k.just_pressed(KeyCode::PageDown)
                || (alt_held && k.just_pressed(KeyCode::ArrowRight));
            let back_pressed =
                k.just_pressed(KeyCode::PageUp) || (alt_held && k.just_pressed(KeyCode::ArrowLeft));
            if next_pressed && !back_pressed {
                if wizard.advance() {
                    step_changed = true;
                    reset_scroll = true;
                    consent.status_message = Some(format!(
                        "{}: {}",
                        wizard.current_step.short_label(),
                        wizard.current_step.heading()
                    ));
                }
            } else if back_pressed && !next_pressed && wizard.go_back() {
                step_changed = true;
                reset_scroll = true;
                consent.status_message = Some(format!(
                    "Returned to {} to review or revise.",
                    wizard.current_step.short_label()
                ));
            }
        }
    }

    if (step_changed || tab_changed)
        && let Some(writer) = sfx_writer.as_mut()
    {
        writer.write(ChamberSfxEvent::new(ChamberSfxKind::ReceptionStepChime));
    }

    if reset_scroll {
        for mut scroll in &mut scroll_panes {
            scroll.y = 0.0;
        }
    }
}

fn set_display_and_vis(node: &mut Node, vis: &mut Visibility, visible: bool) {
    let desired_display = if visible {
        Display::Flex
    } else {
        Display::None
    };
    let desired_vis = if visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if node.display != desired_display {
        node.display = desired_display;
    }
    if *vis != desired_vis {
        *vis = desired_vis;
    }
}

/// Synchronizes Reception wizard step visibility, conditional media drawers, Step 5 sub-tabs,
/// Step 6 conditional consent gates, rail pills, card highlights, and Step 1 overview labels (`<= 9` params).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_reception_wizard_ui(
    wizard: Option<ResMut<ReceptionWizardState>>,
    browser: Res<LocalFileBrowserState>,
    session_defaults: Res<SessionDefaults>,
    safety: Res<SafetyConfig>,
    mantra_bank: Option<Res<UserMantraBank>>,
    mut node_sets: ParamSet<(
        Query<(&ReceptionStepBody, &mut Node, &mut Visibility)>,
        Query<(&mut Node, &mut Visibility), With<ReceptionLocalMediaPanel>>,
        Query<(&mut Node, &mut Visibility), With<ReceptionVideoFormatBlock>>,
        Query<(&mut Node, &mut Visibility), With<ReceptionNavBackButton>>,
        Query<(&mut Node, &mut Visibility), With<ReceptionNavNextButton>>,
        Query<(&ReceptionModulesTabPane, &mut Node, &mut Visibility)>,
        Query<(&mut Node, &mut Visibility), With<ReceptionTier3ConsentGate>>,
        Query<(&mut Node, &mut Visibility), With<ReceptionPainfulConsentGate>>,
    )>,
    mut style_sets: ParamSet<(
        Query<(
            &ReceptionStepRailPill,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut IntakeButtonBaseColor,
        )>,
        Query<(
            &ReceptionMediaChoiceCard,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut IntakeButtonBaseColor,
        )>,
        Query<(
            &ReceptionChamberCard,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut IntakeButtonBaseColor,
        )>,
        Query<(
            &ReceptionModulesTabButton,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut IntakeButtonBaseColor,
        )>,
    )>,
    mut texts: Query<(&IntakeLabel, &mut Text, &mut TextColor)>,
) {
    let Some(mut wizard) = wizard else {
        return;
    };

    if browser.selected_file.is_some() && wizard.media_choice != MediaSourceChoice::LocalFile {
        wizard.media_choice = MediaSourceChoice::LocalFile;
    }

    let cur = wizard.current_step;
    let highest = wizard.highest_unlocked_step;
    let cur_tab = wizard.modules_tab;

    for (body, mut node, mut vis) in &mut node_sets.p0() {
        set_display_and_vis(&mut node, &mut vis, body.0 == cur);
    }

    let show_local_drawer =
        wizard.media_choice == MediaSourceChoice::LocalFile || browser.selected_file.is_some();
    for (mut node, mut vis) in &mut node_sets.p1() {
        set_display_and_vis(&mut node, &mut vis, show_local_drawer);
    }

    let show_video_fmt = is_selected_file_video(&browser);
    for (mut node, mut vis) in &mut node_sets.p2() {
        set_display_and_vis(&mut node, &mut vis, show_video_fmt);
    }

    let show_back = cur.prev().is_some();
    for (mut node, mut vis) in &mut node_sets.p3() {
        set_display_and_vis(&mut node, &mut vis, show_back);
    }

    let show_next = cur.next().is_some();
    for (mut node, mut vis) in &mut node_sets.p4() {
        set_display_and_vis(&mut node, &mut vis, show_next);
    }

    for (pane, mut node, mut vis) in &mut node_sets.p5() {
        set_display_and_vis(&mut node, &mut vis, pane.0 == cur_tab);
    }

    let show_tier3_gate = safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno;
    for (mut node, mut vis) in &mut node_sets.p6() {
        set_display_and_vis(&mut node, &mut vis, show_tier3_gate);
    }

    let show_painful_gate = session_defaults.gaze_punishment == GazePunishmentMode::Painful;
    for (mut node, mut vis) in &mut node_sets.p7() {
        set_display_and_vis(&mut node, &mut vis, show_painful_gate);
    }

    for (pill, mut bg, mut border, mut base) in &mut style_sets.p0() {
        let (col, brd) = if pill.0 == cur {
            (KIOSK_ACCENT_TEAL, KIOSK_INK_PRIMARY)
        } else if pill.0 < cur || pill.0 <= highest {
            (KIOSK_PILL_DONE_BG, KIOSK_ACCENT_TEAL)
        } else {
            (KIOSK_PILL_LOCKED_BG, KIOSK_RULE_BORDER)
        };
        if base.0 != col {
            base.0 = col;
            *bg = BackgroundColor(col);
        }
        *border = BorderColor::all(brd);
    }

    for (card, mut bg, mut border, mut base) in &mut style_sets.p1() {
        let selected = card.0 == wizard.media_choice;
        let (col, brd) = if selected {
            (KIOSK_ACCENT_TEAL_SOFT, KIOSK_ACCENT_TEAL)
        } else {
            (KIOSK_FIELD_BG, KIOSK_RULE_BORDER)
        };
        if base.0 != col {
            base.0 = col;
            *bg = BackgroundColor(col);
        }
        *border = BorderColor::all(brd);
    }

    for (card, mut bg, mut border, mut base) in &mut style_sets.p2() {
        let selected = BUILTIN_ENVIRONMENTS
            .get(card.0)
            .is_some_and(|e| e.id == session_defaults.environment);
        let (col, brd) = if selected {
            (KIOSK_ACCENT_TEAL_SOFT, KIOSK_ACCENT_TEAL)
        } else {
            (KIOSK_PAPER_BG, KIOSK_RULE_BORDER)
        };
        if base.0 != col {
            base.0 = col;
            *bg = BackgroundColor(col);
        }
        *border = BorderColor::all(brd);
    }

    for (btn, mut bg, mut border, mut base) in &mut style_sets.p3() {
        let selected = btn.0 == cur_tab;
        let (col, brd) = if selected {
            (KIOSK_ACCENT_TEAL, KIOSK_INK_PRIMARY)
        } else {
            (KIOSK_FIELD_BG, KIOSK_RULE_BORDER)
        };
        if base.0 != col {
            base.0 = col;
            *bg = BackgroundColor(col);
        }
        *border = BorderColor::all(brd);
    }

    let active_modules = [
        session_defaults.focus_lock != ForcedFocusLockMode::Off,
        session_defaults.gaze_punishment != GazePunishmentMode::Off,
        session_defaults.nod_compliance != NodComplianceMode::Off,
        session_defaults.mind_drain != MindDrainMode::Off,
        session_defaults.fractionation != FractionationMode::Off,
        session_defaults.cognitive_overload != CognitiveOverloadMode::Off,
        session_defaults.unreliable_reality != UnreliableRealityMode::Off,
        mantra_bank
            .as_deref()
            .is_some_and(|b| b.preset != MantraBankPreset::Off),
    ]
    .into_iter()
    .filter(|&on| on)
    .count();

    let media_desc = browser
        .selected_file
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Open-Ended Mode".to_string());
    let welcome_summary = format!(
        "Chamber: {}  Â·  Media: {}  Â·  Safety: {}  Â·  Modules: {} Active",
        environment_display_name(&session_defaults.environment),
        media_desc,
        photosensitivity_tier_label(safety.photosensitivity_tier),
        active_modules
    );

    let next_label = cur
        .next()
        .map(|n| format!("Continue: {} ->", n.short_label()))
        .unwrap_or_else(|| "Continue ->".to_string());

    for (tag, mut text, mut color) in &mut texts {
        match *tag {
            IntakeLabel::WizardStepPill(idx) => {
                if let Some(step) = ReceptionStep::from_index(idx) {
                    let (prefix, col) = if step == cur {
                        ("[>]", Color::WHITE)
                    } else if step < cur || wizard.can_jump_to(step) {
                        ("[OK]", KIOSK_INK_OK)
                    } else {
                        ("[ ]", KIOSK_INK_MUTED)
                    };
                    let desired = format!("{prefix} {}", step.short_label());
                    if text.0 != desired {
                        text.0 = desired;
                    }
                    if color.0 != col {
                        color.0 = col;
                    }
                }
            }
            IntakeLabel::WizardWelcomeSummary => {
                if text.0 != welcome_summary {
                    text.0 = welcome_summary.clone();
                }
            }
            IntakeLabel::WizardNextLabel => {
                if text.0 != next_label {
                    text.0 = next_label.clone();
                }
            }
            IntakeLabel::WizardBackLabel => {
                let desired = cur
                    .prev()
                    .map(|p| format!("<- Back ({})", p.short_label()))
                    .unwrap_or_else(|| "<- Back".to_string());
                if text.0 != desired {
                    text.0 = desired;
                }
            }
            IntakeLabel::WizardModulesTabProtocols => {
                let col = if cur_tab == ModulesTab::Protocols {
                    Color::WHITE
                } else {
                    KIOSK_INK_PRIMARY
                };
                if color.0 != col {
                    color.0 = col;
                }
            }
            IntakeLabel::WizardModulesTabHardware => {
                let col = if cur_tab == ModulesTab::AudioAndDevices {
                    Color::WHITE
                } else {
                    KIOSK_INK_PRIMARY
                };
                if color.0 != col {
                    color.0 = col;
                }
            }
            _ => {}
        }
    }
}

/// Refreshes Step 5 tab badges, Step 5 Painful aversion note, and Step 6 Session Dossier summaries
/// (`14` Bevy parameters, strictly `<= 16`).
#[allow(clippy::too_many_arguments)]
pub fn sync_reception_dossier_labels(
    browser: Res<LocalFileBrowserState>,
    video_projection: Res<VideoProjectionConfig>,
    visualizer: Res<VisualizerConfig>,
    session_defaults: Res<SessionDefaults>,
    comfort: Res<ComfortConfig>,
    mantra_bank: Option<Res<UserMantraBank>>,
    ambience: Option<Res<ChamberAmbienceConfig>>,
    mic_breath: Option<Res<MicBreathSyncConfig>>,
    intiface: Option<Res<IntifaceConfig>>,
    calibration: Res<PostureCalibration>,
    photic_cfg: Option<Res<EntrainmentHeadsetConfig>>,
    photic_unlock: Option<Res<EntrainmentUnlockState>>,
    mut labels: Query<(&IntakeLabel, &mut Text, Option<&mut TextColor>)>,
) {
    let mut active_protocol_names: Vec<&'static str> = Vec::new();
    if session_defaults.focus_lock != ForcedFocusLockMode::Off {
        active_protocol_names.push("Focus Lock");
    }
    if session_defaults.nod_compliance != NodComplianceMode::Off {
        active_protocol_names.push("Nod Prompts");
    }
    if session_defaults.gaze_punishment != GazePunishmentMode::Off {
        active_protocol_names.push(match session_defaults.gaze_punishment {
            GazePunishmentMode::Mild => "Gaze Mild",
            GazePunishmentMode::Strict => "Gaze Strict",
            GazePunishmentMode::Painful => "Gaze PAINFUL",
            GazePunishmentMode::Off => "",
        });
    }
    if session_defaults.pause_media_on_look_away {
        active_protocol_names.push("Pause-LookAway");
    }
    if session_defaults.mind_drain != MindDrainMode::Off {
        active_protocol_names.push("Mind Drain");
    }
    if session_defaults.fractionation != FractionationMode::Off {
        active_protocol_names.push("Fractionation");
    }
    if session_defaults.cognitive_overload != CognitiveOverloadMode::Off {
        active_protocol_names.push("Split-Mind");
    }
    if session_defaults.unreliable_reality != UnreliableRealityMode::Off {
        active_protocol_names.push("Reality Drift");
    }

    let protocol_count = active_protocol_names.len();
    let tab_protocols_text = if protocol_count == 0 {
        "Tab A: Conditioning Protocols (All Off)".to_string()
    } else {
        format!("Tab A: Conditioning Protocols ({protocol_count} Active)")
    };

    let hum_on = ambience.as_deref().is_some_and(|a| a.hum_enabled);
    let noise_label = ambience
        .as_deref()
        .map(|a| a.noise_mode.label())
        .unwrap_or("Off");
    let beat_label = ambience
        .as_deref()
        .map(|a| a.binaural_preset.label())
        .unwrap_or("Off");
    let mic_on = mic_breath.as_deref().is_some_and(|m| m.enabled);
    let intiface_on = intiface.as_deref().is_some_and(|i| i.enabled);
    let intiface_cap_pct = intiface
        .as_deref()
        .map(|i| (i.max_intensity_cap * 100.0).round() as u32)
        .unwrap_or(75);
    let photic_unlocked = photic_unlock
        .as_deref()
        .is_some_and(|u| u.unlocked_for_session);
    let photic_armed = photic_unlocked && photic_cfg.as_deref().is_some_and(|c| c.enabled);

    let tab_hw_text = format!(
        "Tab B: Audio & Devices (Hum {} Â· Intiface {}{})",
        if hum_on { "On" } else { "Off" },
        if intiface_on { "On" } else { "Off" },
        if photic_armed {
            " Â· Visor ARMED"
        } else {
            ""
        }
    );

    let is_painful = session_defaults.gaze_punishment == GazePunishmentMode::Painful;
    let painful_note = if is_painful {
        (
            format!(
                "PAINFUL HARSH AVERSION ARMED: 0.35s grace, 1.8-3.6 kHz <= -8 dB audio, peripheral glare & staccato bursts (Intiface Cap {intiface_cap_pct}%). Explicit confirmation required on Step 6 Sign-Off."
            ),
            Some(KIOSK_INK_WARN),
        )
    } else {
        (
            "Opt-in correction: Mild/Strict use a 0.8s grace window. Painful Harsh Aversion (0.35s grace, 1.8-3.6 kHz <= -8 dB, peripheral glare, staccato max-cap bursts; 0ms safeword cutoff) requires explicit Step 6 Sign-Off confirmation."
                .to_string(),
            Some(KIOSK_INK_MUTED),
        )
    };

    let media_summary = match &browser.selected_file {
        Some(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            if is_selected_file_video(&browser) {
                format!(
                    "Media: {name} ({} Â· {}) Â· Sidecar: {}",
                    video_projection.spec.projection.label(),
                    video_projection.spec.stereo.label(),
                    browser.sidecar_summary()
                )
            } else {
                format!(
                    "Media: {name} (Audio) Â· Sidecar: {}",
                    browser.sidecar_summary()
                )
            }
        }
        None => {
            if browser.attached_sidecars.is_empty() {
                "Media: Open-Ended Mode (Visuals, Mantras & Synth â€” Exit via Safeword)"
                    .to_string()
            } else {
                format!(
                    "Media: Open-Ended Mode + Sidecar ({})",
                    browser.sidecar_summary()
                )
            }
        }
    };

    let cond_mode = match session_defaults.conditioning_mode {
        ConditioningMode::ActiveResistance => "Active Resistance",
        ConditioningMode::PassiveSurrender => "Passive Surrender",
    };
    let end_mode = match session_defaults.end_behavior {
        EndBehavior::Aftercare => "Aftercare Awakening",
        EndBehavior::SleepFade => "Sleep Fade-Out",
    };
    let mantra_label = mantra_bank
        .as_deref()
        .map(|b| b.preset.label())
        .unwrap_or("Off");
    let chamber_summary = format!(
        "Chamber: {} Â· {} Â· {} Â· {} ({}) Â· Mantras: {}",
        environment_display_name(&session_defaults.environment),
        cond_mode,
        end_mode,
        visualizer.mode.label(),
        visualizer.palette.label(),
        mantra_label
    );

    let posture_label = match comfort.default_posture {
        PostureMode::Reclined => "Reclined",
        PostureMode::Upright => "Upright",
    };
    let layout = ArmrestLayout::from_comfort(&comfort);
    let fit_summary = format!(
        "Chair Fit & Display: {} ({}) Â· Armrests W +/-{}cm / H {}cm / D {}cm Â· Elastic {} Â· {}",
        posture_label,
        if calibration.calibrated {
            "Calibrated"
        } else {
            "Default"
        },
        (layout.half_width_m * 100.0).round() as i32,
        (layout.top_y * 100.0).round() as i32,
        (layout.anchor_z * 100.0).round() as i32,
        if comfort.enable_elastic_restraint_haptics {
            "On"
        } else {
            "Off"
        },
        comfort.stereo_desktop_mode.label()
    );

    let modules_desc = if active_protocol_names.is_empty() {
        "All Modules Off".to_string()
    } else {
        active_protocol_names.join(", ")
    };
    let visor_state = if photic_armed {
        "ARMED"
    } else if photic_unlocked {
        "Unlocked (Off)"
    } else {
        "Locked"
    };
    let protocols_summary = format!(
        "Protocols & Gear: {modules_desc} Â· Hum {} / Noise {noise_label} / Beat {beat_label} Â· Mic {} Â· Intiface {} ({intiface_cap_pct}% cap) Â· Visor {visor_state}",
        if hum_on { "On" } else { "Off" },
        if mic_on { "On" } else { "Off" },
        if intiface_on { "On" } else { "Off" },
    );

    let painful_cap_hint = format!(
        "Session-Scoped Consent Required: Painful Look-Away Aversion sends up to your {intiface_cap_pct}% Intiface Cap and 1.8-3.6 kHz <= -8 dB audio cues (never persisted across sessions)."
    );

    for (tag, mut text, color_opt) in &mut labels {
        let (desired, desired_col) = match *tag {
            IntakeLabel::WizardModulesTabProtocols => (tab_protocols_text.as_str(), None),
            IntakeLabel::WizardModulesTabHardware => (tab_hw_text.as_str(), None),
            IntakeLabel::StepModulesPainfulNote => (painful_note.0.as_str(), painful_note.1),
            IntakeLabel::DossierMediaSummary => (media_summary.as_str(), None),
            IntakeLabel::DossierChamberSummary => (chamber_summary.as_str(), None),
            IntakeLabel::DossierFitSummary => (fit_summary.as_str(), None),
            IntakeLabel::DossierProtocolsSummary => (protocols_summary.as_str(), None),
            IntakeLabel::DossierPainfulCapHint => (painful_cap_hint.as_str(), None),
            _ => continue,
        };
        if text.0 != desired {
            text.0 = desired.to_string();
        }
        if let (Some(col), Some(mut tc)) = (desired_col, color_opt)
            && tc.0 != col
        {
            tc.0 = col;
        }
    }
}
