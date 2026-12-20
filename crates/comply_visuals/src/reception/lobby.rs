use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::camera::visibility::Visibility;
use bevy::color::{Color, LinearRgba};
use bevy::ecs::entity::Entity;
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::query::{Changed, With};
use bevy::ecs::system::{Commands, Query, Res, ResMut, SystemParam};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::material::AlphaMode;
use bevy::math::Vec3;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::text::TextColor;
use bevy::time::Time;
use bevy::transform::components::Transform;
use bevy::ui::widget::Text;
use bevy::ui::{
    BackgroundColor, ComputedNode, Display, Interaction, Node, ScrollPosition, UiGlobalTransform,
};
use bevy::window::{PrimaryWindow, Window};
use comply_director::{
    MantraBankPreset, RequestSessionTransition, SessionMediaMode, SessionState, UserMantraBank,
};
use comply_dsp::{
    ChamberAmbienceConfig, ChamberSfxEvent, ChamberSfxKind, MIC_BREATH_PRIVACY_NOTE,
    MicBreathSyncConfig,
};
use comply_media::{
    LoadMediaCommand, LoadMemoryAudioCommand, LoadMemorySidecarCommand, LoadWebVideoCommand,
    MediaSessionHandle, MediaTransportCommand,
};
use comply_safety::{
    CognitiveOverloadMode, ComfortConfig, ConditioningMode, EndBehavior, EntrainmentHeadsetConfig,
    EntrainmentProgram, EntrainmentUnlockState, ForcedFocusLockMode, FractionationMode,
    GazePunishmentMode, IntifaceConfig, IntifaceConnectionState, IntifaceControlEvent,
    IntifaceStatusSnapshot, MindDrainMode, NodComplianceMode, PHOTIC_HOLD_UNLOCK_SECS,
    PhotosensitivityTier, PostureMode, PrivacyConfig, ProfilePath, SafetyConfig, SessionDefaults,
    SessionDesignationConfig, UnreliableRealityMode, UserProfile,
};
use comply_xr::{
    CalibratePostureEvent, HandSide, PostureCalibration, XrBackendMode, XrInputSnapshot,
};
use tracing::{info, warn};

use crate::file_browser::{BrowserEntryKind, LocalFileBrowserState, NativeFilePickerState};
use crate::reception::cli_export::{CliClipboardSink, CliExportSnapshot, format_session_cli_args};
use crate::reception::layout::{KIOSK_INK_MUTED, KIOSK_INK_OK, KIOSK_INK_PRIMARY, KIOSK_INK_WARN};
use crate::reception::types::{
    ARMREST_CAPTURE_COUNTDOWN_SECS, ARMREST_DUAL_GRIP_HOLD_SECS, ARMREST_MANUAL_STEP_M,
    ArmrestCalibrationState, ArmrestGhostPreview, INTAKE_STUDIO_CLEAR_COLOR, IntakeButtonAction,
    IntakeButtonBaseColor, IntakeCollapsibleBody, IntakeConsentState, IntakeFormSection,
    IntakeFormSectionState, IntakeLabel, IntakeLobbyEntity, IntakeScrollPane,
    build_armrest_ghost_mesh, compute_button_interaction_color, environment_display_name,
    next_environment_id, photosensitivity_tier_label, photosensitivity_tier_notice,
};
use crate::restraint_models::ArmrestLayout;
use crate::stereo_compositor::StereoUiCursorState;
use crate::video_projection::VideoProjectionConfig;
use crate::visualizer::VisualizerConfig;
use crate::vr_world_ui::VrUiPointerState;

#[allow(clippy::too_many_arguments)]
pub fn enter_intake_lobby(
    mut commands: Commands,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut browser: ResMut<LocalFileBrowserState>,
    picker: Option<Res<NativeFilePickerState>>,
    mut consent: Option<ResMut<IntakeConsentState>>,
    privacy: Res<PrivacyConfig>,
    comfort: Option<Res<ComfortConfig>>,
    backend: Option<Res<XrBackendMode>>,
    mut armrest_cal: Option<ResMut<ArmrestCalibrationState>>,
    mut form_sections: Option<ResMut<IntakeFormSectionState>>,
    wizard: Option<ResMut<crate::reception::ReceptionWizardState>>,
    mut clipboard_state: Option<ResMut<crate::reception::ReceptionClipboardState>>,
) {
    if let Some(clear) = clear_color.as_mut() {
        clear.0 = INTAKE_STUDIO_CLEAR_COLOR;
    }

    if let Some(p) = picker {
        // Discard any stale native dialog results from a prior session before entering lobby.
        let _ = p.poll_result();
    }
    if let Some(c) = consent.as_deref_mut() {
        c.painful_punishment_acknowledged = false;
        c.copy_args_feedback_secs = 0.0;
        c.status_message = c.pending_boot_notice.take();
    }
    if let Some(sec) = form_sections.as_deref_mut() {
        sec.reset_defaults();
    }
    let is_openxr = backend
        .as_deref()
        .is_some_and(|b| *b == XrBackendMode::OpenXr);
    let has_wizard = wizard.is_some();
    if let Some(mut wiz) = wizard {
        wiz.reset(browser.selected_file.is_some());
        if let Some(c) = consent.as_deref_mut()
            && std::mem::take(&mut c.pending_boot_jump_to_sign_off)
        {
            wiz.current_step = crate::reception::ReceptionStep::SignOff;
            wiz.highest_unlocked_step = crate::reception::ReceptionStep::SignOff;
        }
    }
    if let Some(cs) = clipboard_state.as_deref_mut() {
        cs.reset_for_lobby();
    }
    let show_preview = if let Some(cal) = armrest_cal.as_deref_mut() {
        cal.reset_for_lobby(is_openxr && !has_wizard);
        cal.show_preview
    } else {
        is_openxr && !has_wizard
    };

    browser.enforce_privacy(privacy.remember_recent_files);
    browser.refresh();

    // 1. Calm, warm modern wellness/clinical 3D Reception Lounge (`FEAT-53`).
    crate::reception::spawn_reception_lounge(
        &mut commands,
        meshes.as_deref_mut(),
        materials.as_deref_mut(),
    );

    if let (Some(meshes), Some(materials)) = (meshes.as_mut(), materials.as_mut()) {
        // Lightweight translucent 3D armrest alignment ghost pads (`FEAT-41`, 2 draw calls total).
        let layout = comfort
            .as_deref()
            .map(ArmrestLayout::from_comfort)
            .unwrap_or_default();
        let ghost_mesh = meshes.add(build_armrest_ghost_mesh());
        let initial_vis = if show_preview {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        for (side, sx) in [(HandSide::Left, -1.0_f32), (HandSide::Right, 1.0_f32)] {
            let ghost_mat = materials.add(StandardMaterial {
                base_color: Color::srgba(0.24, 0.78, 0.90, 0.30),
                emissive: LinearRgba::new(0.06, 0.22, 0.28, 1.0),
                alpha_mode: AlphaMode::Blend,
                unlit: true,
                ..Default::default()
            });
            commands.spawn((
                IntakeLobbyEntity,
                ArmrestGhostPreview {
                    side,
                    material: ghost_mat.clone(),
                },
                Mesh3d(ghost_mesh.clone()),
                MeshMaterial3d(ghost_mat),
                Transform::from_xyz(sx * layout.half_width_m, layout.top_y, layout.anchor_z),
                initial_vis,
            ));
        }
    }

    // 2. Reception Lounge Diegetic Intake Clipboard UI (`FEAT-54`, `FEAT-55`, `FEAT-58`).
    crate::reception::spawn_reception_wizard_ui_for_mode(&mut commands, is_openxr);

    info!(target: "comply::visuals", "Spawned Reception Lounge studio and Intake Clipboard UI");
}

pub fn poll_native_file_picker(
    picker: Res<NativeFilePickerState>,
    privacy: Res<PrivacyConfig>,
    mut browser: ResMut<LocalFileBrowserState>,
    mut video_projection: ResMut<VideoProjectionConfig>,
    mut consent: ResMut<IntakeConsentState>,
) {
    picker.ensure_web_drop_listeners();

    if let Some(result) = picker.poll_result() {
        match result {
            Some(path) => {
                let display = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                video_projection.apply_auto_detected(&path);
                browser.select_file(path, privacy.remember_recent_files);
                consent.status_message = Some(format!("Selected media: {display}"));
            }
            None => {
                consent.status_message = Some("File picker cancelled.".to_string());
            }
        }
    }

    let picked_files = picker.poll_picked_files();
    if !picked_files.is_empty() {
        let mut last_status = None;
        for picked in picked_files {
            if let crate::file_browser::PickedLocalFile::WebVideo { ref name } = picked {
                video_projection.apply_auto_detected(std::path::Path::new(name));
            }
            last_status = Some(browser.apply_picked_file(picked));
        }
        if let Some(msg) = last_status {
            consent.status_message = Some(msg);
        }
    }
}

#[derive(SystemParam)]
pub struct IntakeActionEvents<'w> {
    calibrate: MessageWriter<'w, CalibratePostureEvent>,
    load_media: MessageWriter<'w, LoadMediaCommand>,
    load_memory_audio: Option<MessageWriter<'w, LoadMemoryAudioCommand>>,
    load_memory_sidecar: Option<MessageWriter<'w, LoadMemorySidecarCommand>>,
    load_web_video: Option<MessageWriter<'w, LoadWebVideoCommand>>,
    transport: Option<MessageWriter<'w, MediaTransportCommand>>,
    media_mode: Option<ResMut<'w, SessionMediaMode>>,
    sfx: Option<MessageWriter<'w, ChamberSfxEvent>>,
    transition: MessageWriter<'w, RequestSessionTransition>,
}

#[allow(clippy::too_many_arguments)]
pub fn handle_intake_lobby_interactions(
    mut interactions: Query<
        (
            &Interaction,
            &IntakeButtonAction,
            Option<&IntakeButtonBaseColor>,
            Option<&mut BackgroundColor>,
        ),
        Changed<Interaction>,
    >,
    backend: Option<Res<XrBackendMode>>,
    picker: Res<NativeFilePickerState>,
    mut browser: ResMut<LocalFileBrowserState>,
    mut video_projection: ResMut<VideoProjectionConfig>,
    mut visualizer: ResMut<VisualizerConfig>,
    mut ambience: Option<ResMut<ChamberAmbienceConfig>>,
    mut mantra_bank: Option<ResMut<UserMantraBank>>,
    mut safety: ResMut<SafetyConfig>,
    mut comfort: ResMut<ComfortConfig>,
    mut session_defaults: ResMut<SessionDefaults>,
    privacy: Res<PrivacyConfig>,
    profile_path: Res<ProfilePath>,
    mut consent: ResMut<IntakeConsentState>,
    mut events: IntakeActionEvents,
) {
    let is_openxr = backend
        .as_deref()
        .is_some_and(|b| *b == XrBackendMode::OpenXr);

    for (interaction, action, base_color, bg_opt) in &mut interactions {
        if let (Some(base), Some(mut bg)) = (base_color, bg_opt) {
            bg.0 = compute_button_interaction_color(base.0, *interaction);
        }
        if *interaction != Interaction::Pressed {
            continue;
        }

        match *action {
            IntakeButtonAction::OpenNativeFilePicker => {
                if is_openxr {
                    consent.status_message = Some(
                        "OS file dialog is disabled in OpenXR VR mode — use the built-in 3D file browser on the left."
                            .to_string(),
                    );
                } else if comfort.stereo_desktop_mode.is_active() {
                    consent.status_message = Some(
                        "OS file dialog is disabled in SBS 3D mode (unreadable in AR glasses) — use the built-in stereo file browser on the left."
                            .to_string(),
                    );
                } else {
                    picker.open_dialog(browser.current_dir.clone());
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        consent.status_message = Some("Opened OS file picker...".to_string());
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        consent.status_message = Some(
                            "Select local audio or video (and optional .comply.toml/.srt/.lrc sidecar) — 100% local in-browser..."
                                .to_string(),
                        );
                    }
                }
            }
            IntakeButtonAction::AttachSidecarFile => {
                if is_openxr || comfort.stereo_desktop_mode.is_active() {
                    consent.status_message = Some(
                        "OS sidecar dialog is disabled in OpenXR VR / SBS 3D mode; place sibling .comply.toml/.srt/.lrc files beside media."
                            .to_string(),
                    );
                } else {
                    picker.open_sidecar_dialog(browser.current_dir.clone());
                    consent.status_message =
                        Some("Select a .comply.toml, .srt, or .lrc sidecar file...".to_string());
                }
            }
            IntakeButtonAction::BrowserUp => {
                browser.navigate_up();
            }
            IntakeButtonAction::BrowserDrives => {
                browser.open_drives_view();
            }
            IntakeButtonAction::BrowserPrevPage => {
                browser.prev_page();
            }
            IntakeButtonAction::BrowserNextPage => {
                browser.next_page();
            }
            IntakeButtonAction::ClearSelectedMedia => {
                browser.clear_selection();
                consent.status_message = Some(
                    "Media cleared — ready for Open-Ended Mode (visuals, mantras & chamber synth; exit anytime via Safeword)."
                        .to_string(),
                );
            }
            IntakeButtonAction::BrowserRow(row_idx) => {
                if let Some(entry) = browser.visible_entries().get(row_idx).cloned() {
                    match entry.kind {
                        BrowserEntryKind::Drive | BrowserEntryKind::Directory => {
                            browser.navigate_to(entry.path);
                        }
                        BrowserEntryKind::MediaFile => {
                            let name = entry.name.clone();
                            video_projection.apply_auto_detected(&entry.path);
                            browser.select_file(entry.path, privacy.remember_recent_files);
                            consent.status_message = Some(format!("Selected media: {name}"));
                        }
                    }
                }
            }
            IntakeButtonAction::CycleVideoProjection => {
                video_projection.cycle_projection();
                consent.status_message = Some(format!(
                    "Video projection override: {}",
                    video_projection.spec.projection.label()
                ));
            }
            IntakeButtonAction::CycleVideoStereo => {
                video_projection.cycle_stereo();
                consent.status_message = Some(format!(
                    "Video stereo layout override: {}",
                    video_projection.spec.stereo.label()
                ));
            }
            IntakeButtonAction::CycleVisualizer => {
                visualizer.mode = visualizer.mode.next();
                session_defaults.visualizer_mode = visualizer.mode.slug().to_string();
                consent.status_message =
                    Some(format!("Visualizer set to {}", visualizer.mode.label()));
            }
            IntakeButtonAction::CycleVisualizerPalette => {
                visualizer.cycle_palette();
                session_defaults.visualizer_palette = visualizer.palette.slug().to_string();
                consent.status_message = Some(format!(
                    "Visualizer palette: {}",
                    visualizer.palette.label()
                ));
            }
            IntakeButtonAction::ToggleVisualizerDirection => {
                visualizer.spiral_inward = !visualizer.spiral_inward;
                session_defaults.spiral_inward = visualizer.spiral_inward;
                consent.status_message = Some(if visualizer.spiral_inward {
                    "Visualizer flow: Inward draw".to_string()
                } else {
                    "Visualizer flow: Outward expansion".to_string()
                });
            }
            IntakeButtonAction::CycleEnvironment => {
                let next_env = next_environment_id(&session_defaults.environment);
                let desc = comply_director::resolve_environment_descriptor(next_env);
                session_defaults.environment = next_env.to_string();
                consent.status_message = Some(format!(
                    "Environment: {} — {}",
                    desc.display_name, desc.tagline
                ));
            }
            IntakeButtonAction::MatchChamberTheme => {
                let (pal, mantra) = match session_defaults.environment.as_str() {
                    comply_director::ENV_DOLLHOUSE_SALON => (
                        crate::visualizer::VisualizerPalette::BubblegumGlow,
                        comply_director::MantraBankPreset::PinkDrift,
                    ),
                    comply_director::ENV_DRONE_HIVE => (
                        crate::visualizer::VisualizerPalette::CyberHive,
                        comply_director::MantraBankPreset::DroneProtocol,
                    ),
                    comply_director::ENV_MEDICAL_SUITE => (
                        crate::visualizer::VisualizerPalette::SurgicalMint,
                        comply_director::MantraBankPreset::CalmSurrender,
                    ),
                    comply_director::ENV_PADDED_CELL => (
                        crate::visualizer::VisualizerPalette::SoftSanctuary,
                        comply_director::MantraBankPreset::CalmSurrender,
                    ),
                    comply_director::ENV_KENNEL_CAGE => (
                        crate::visualizer::VisualizerPalette::WarmCollarAmber,
                        comply_director::MantraBankPreset::GoodPet,
                    ),
                    comply_director::ENV_MASSAGE_PARLOR => (
                        crate::visualizer::VisualizerPalette::WarmLotusAmber,
                        comply_director::MantraBankPreset::SpaMelt,
                    ),
                    comply_director::ENV_RETRO_CRT_LAB => (
                        crate::visualizer::VisualizerPalette::AmberTerminal,
                        comply_director::MantraBankPreset::CalmSurrender,
                    ),
                    comply_director::ENV_MONOLITH_VOID => (
                        crate::visualizer::VisualizerPalette::DeepIndigo,
                        comply_director::MantraBankPreset::SleepDrift,
                    ),
                    _ => (
                        crate::visualizer::VisualizerPalette::ClinicalCyan,
                        comply_director::MantraBankPreset::DeepFocus,
                    ),
                };
                visualizer.apply_palette(pal);
                session_defaults.visualizer_palette = pal.slug().to_string();
                if let Some(bank) = mantra_bank.as_deref_mut() {
                    bank.preset = mantra;
                }
                consent.status_message = Some(format!(
                    "Matched chamber theme: {} palette + {} mantras",
                    pal.label(),
                    mantra.label()
                ));
            }
            IntakeButtonAction::ToggleConditioningMode => {
                session_defaults.conditioning_mode = match session_defaults.conditioning_mode {
                    ConditioningMode::ActiveResistance => ConditioningMode::PassiveSurrender,
                    ConditioningMode::PassiveSurrender => ConditioningMode::ActiveResistance,
                };
            }
            IntakeButtonAction::CycleUnreliableReality => {
                session_defaults.unreliable_reality = session_defaults.unreliable_reality.next();
                consent.status_message = Some(match session_defaults.unreliable_reality {
                    comply_safety::UnreliableRealityMode::Off => {
                        "Reality Drift: Off (all in-chamber telemetry & mantras stay literal)."
                            .to_string()
                    }
                    comply_safety::UnreliableRealityMode::Subtle => {
                        "Reality Drift: Subtle (opt-in elastic HUD clock, serene denial & slow mantra shifts; Pause & Safeword stay 100% honest)."
                            .to_string()
                    }
                    comply_safety::UnreliableRealityMode::Playful => {
                        "Reality Drift: Playful (opt-in elastic HUD, serene denial, morphing in-chamber prompt & mantra shifts; Pause & Safeword stay 100% honest)."
                            .to_string()
                    }
                });
            }
            IntakeButtonAction::CycleFocusLock => {
                session_defaults.focus_lock = session_defaults.focus_lock.next();
                consent.status_message = Some(format!(
                    "Forced Focus Lock gaze drill: {} (comfort-bounded <= 12° yaw, 0ms safeword cutoff).",
                    session_defaults.focus_lock.label()
                ));
            }
            IntakeButtonAction::CycleGazePunishment => {
                session_defaults.gaze_punishment = session_defaults.gaze_punishment.next();
                consent.painful_punishment_acknowledged = false;
                consent.status_message = Some(if session_defaults.gaze_punishment.is_painful() {
                    "Gaze Enforcement: Painful (Harsh Aversion — session-scoped). Review Intiface Intensity Cap and confirm Step 6 Sign-Off notice before starting."
                        .to_string()
                } else {
                    format!(
                        "Gaze Enforcement: {} (0.8s grace window, instant relief on return, zero cross-violation escalation, 0ms safeword cutoff).",
                        session_defaults.gaze_punishment.label()
                    )
                });
            }
            IntakeButtonAction::TogglePainfulPunishmentAck => {
                if session_defaults.gaze_punishment == GazePunishmentMode::Painful {
                    consent.painful_punishment_acknowledged =
                        !consent.painful_punishment_acknowledged;
                }
            }
            IntakeButtonAction::TogglePauseMediaOnLookAway => {
                session_defaults.pause_media_on_look_away =
                    !session_defaults.pause_media_on_look_away;
                consent.status_message = Some(format!(
                    "Pause Media on Look-Away (>1.5s): {} (independent toggle).",
                    if session_defaults.pause_media_on_look_away {
                        "On"
                    } else {
                        "Off"
                    }
                ));
            }
            IntakeButtonAction::ToggleGazePunishmentIntiface => {
                session_defaults.gaze_punishment_intiface_mode =
                    session_defaults.gaze_punishment_intiface_mode.next();
                consent.status_message = Some(format!(
                    "Intiface Look-Away Mode: {}.",
                    session_defaults.gaze_punishment_intiface_mode.label()
                ));
            }
            IntakeButtonAction::CycleNodCompliance => {
                session_defaults.nod_compliance = session_defaults.nod_compliance.next();
                consent.status_message = Some(format!(
                    "Physical Nod-to-Confirm prompts: {} (posture-agnostic HMD nod or [N] fallback; suppressed in SleepFade).",
                    session_defaults.nod_compliance.label()
                ));
            }
            IntakeButtonAction::CycleMindDrain => {
                session_defaults.mind_drain = session_defaults.mind_drain.next();
                consent.status_message = Some(format!(
                    "Mind-Drain / Identity Overwrite: {} (cognitive drain HUD & peripheral room tunneling; 0ms safeword cutoff).",
                    session_defaults.mind_drain.label()
                ));
            }
            IntakeButtonAction::CycleSessionDesignation => {
                // Handled by `handle_intake_mic_breath_toggle` (strictly RAM-only; never saved to profile.toml).
            }
            IntakeButtonAction::CycleFractionation => {
                session_defaults.fractionation = session_defaults.fractionation.next();
                consent.status_message = Some(format!(
                    "Fractionation Engine: {} (escalating Surfacing -> Deep Flood cycles; auto-suppressed in SleepFade).",
                    session_defaults.fractionation.label()
                ));
            }
            IntakeButtonAction::CycleCognitiveOverload => {
                session_defaults.cognitive_overload = session_defaults.cognitive_overload.next();
                consent.status_message = Some(format!(
                    "Split-Mind Cognitive Overload: {} (dual-tap 320ms/680ms whispers, breath imprints & Intense stereo split; 0ms safeword cutoff).",
                    session_defaults.cognitive_overload.label()
                ));
            }
            IntakeButtonAction::ToggleEndBehavior => {
                session_defaults.end_behavior = match session_defaults.end_behavior {
                    EndBehavior::Aftercare => EndBehavior::SleepFade,
                    EndBehavior::SleepFade => EndBehavior::Aftercare,
                };
            }
            IntakeButtonAction::CyclePhotosensitivityTier => {
                safety.photosensitivity_tier = match safety.photosensitivity_tier {
                    PhotosensitivityTier::StrictSafe => PhotosensitivityTier::GentleEntrainment,
                    PhotosensitivityTier::GentleEntrainment => PhotosensitivityTier::ExpandedHypno,
                    PhotosensitivityTier::ExpandedHypno => PhotosensitivityTier::StrictSafe,
                };
                // Require fresh explicit acknowledgement each time Tier 3 is selected.
                consent.expanded_hypno_acknowledged = false;
            }
            IntakeButtonAction::ToggleExpandedHypnoAck => {
                if safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno {
                    consent.expanded_hypno_acknowledged = !consent.expanded_hypno_acknowledged;
                }
            }
            IntakeButtonAction::TogglePostureMode => {
                comfort.default_posture = match comfort.default_posture {
                    PostureMode::Reclined => PostureMode::Upright,
                    PostureMode::Upright => PostureMode::Reclined,
                };
            }
            IntakeButtonAction::CalibratePosture => {
                events.calibrate.write(CalibratePostureEvent {
                    mode: Some(comfort.default_posture),
                    instant: false,
                });
                consent.status_message = Some(format!(
                    "Calibrated posture ({:?}).",
                    comfort.default_posture
                ));
            }
            IntakeButtonAction::ToggleChamberHum => {
                if let Some(cfg) = ambience.as_deref_mut() {
                    cfg.hum_enabled = !cfg.hum_enabled;
                    consent.status_message = Some(format!(
                        "Chamber ambience hum {}",
                        if cfg.hum_enabled {
                            "enabled (-6 dB speech ducking)"
                        } else {
                            "muted"
                        }
                    ));
                }
            }
            IntakeButtonAction::CycleNoiseBed => {
                if let Some(cfg) = ambience.as_deref_mut() {
                    cfg.noise_mode = cfg.noise_mode.next();
                    consent.status_message =
                        Some(format!("Entrainment noise bed: {}", cfg.noise_mode.label()));
                }
            }
            IntakeButtonAction::CycleBinauralBeat => {
                if let Some(cfg) = ambience.as_deref_mut() {
                    cfg.binaural_preset = cfg.binaural_preset.next();
                    consent.status_message = Some(format!(
                        "Binaural carrier preset: {}",
                        cfg.binaural_preset.label()
                    ));
                }
            }
            IntakeButtonAction::SynthGainDown => {
                if let Some(cfg) = ambience.as_deref_mut() {
                    cfg.step_synth_gain(-0.05);
                }
            }
            IntakeButtonAction::SynthGainUp => {
                if let Some(cfg) = ambience.as_deref_mut() {
                    cfg.step_synth_gain(0.05);
                }
            }
            IntakeButtonAction::CycleMantraBank => {
                if let Some(bank) = mantra_bank.as_deref_mut() {
                    bank.preset = bank.preset.next();
                    consent.status_message = Some(format!(
                        "Fallback Mantra Bank: {} (used when no sidecar captions exist)",
                        bank.preset.label()
                    ));
                }
            }
            IntakeButtonAction::CycleMantraStyle => {
                if let Some(bank) = mantra_bank.as_deref_mut() {
                    bank.style = bank.style.next();
                    consent.status_message =
                        Some(format!("Mantra display style: {}", bank.style.label()));
                }
            }
            IntakeButtonAction::WizardBack
            | IntakeButtonAction::WizardNext
            | IntakeButtonAction::WizardJumpStep(_)
            | IntakeButtonAction::WizardSelectOpenEnded
            | IntakeButtonAction::WizardSelectLocalMedia
            | IntakeButtonAction::WizardSelectModulesTab(_)
            | IntakeButtonAction::SelectEnvironment(_)
            | IntakeButtonAction::ScrollSettingsUp
            | IntakeButtonAction::ScrollSettingsDown
            | IntakeButtonAction::AlignArmrestsToHands
            | IntakeButtonAction::ToggleArmrestPreview
            | IntakeButtonAction::ArmrestWidthDown
            | IntakeButtonAction::ArmrestWidthUp
            | IntakeButtonAction::ArmrestHeightDown
            | IntakeButtonAction::ArmrestHeightUp
            | IntakeButtonAction::ArmrestDepthDown
            | IntakeButtonAction::ArmrestDepthUp
            | IntakeButtonAction::ResetArmrests
            | IntakeButtonAction::ToggleMicBreathSync
            | IntakeButtonAction::CycleStereoDesktopMode
            | IntakeButtonAction::CycleVrMirrorMode
            | IntakeButtonAction::ToggleVrMirrorFraming
            | IntakeButtonAction::ToggleElasticRestraintHaptics
            | IntakeButtonAction::ToggleIntiface
            | IntakeButtonAction::IntifaceScan
            | IntakeButtonAction::IntifaceTestPulse
            | IntakeButtonAction::CycleIntifaceDriveMode
            | IntakeButtonAction::IntifaceCapDown
            | IntakeButtonAction::IntifaceCapUp
            | IntakeButtonAction::TogglePhoticWaiverAck
            | IntakeButtonAction::HoldPhoticUnlock
            | IntakeButtonAction::TogglePhoticEnabled
            | IntakeButtonAction::CyclePhoticProgram
            | IntakeButtonAction::CyclePhoticDisplayMode
            | IntakeButtonAction::CyclePhoticVisorStyle
            | IntakeButtonAction::CyclePhoticWaveform
            | IntakeButtonAction::TogglePhoticBinauralLock
            | IntakeButtonAction::TogglePhoticPeripheralBlock
            | IntakeButtonAction::PhoticBrightnessDown
            | IntakeButtonAction::PhoticBrightnessUp
            | IntakeButtonAction::PhoticHzDown
            | IntakeButtonAction::PhoticHzUp
            | IntakeButtonAction::ToggleSectionConditioningModules
            | IntakeButtonAction::ToggleSectionAudioHardware
            | IntakeButtonAction::ToggleSectionPhoticAddendum
            | IntakeButtonAction::RecenterClipboard
            | IntakeButtonAction::CopyCliArguments => {
                // Handled by dedicated Reception helper systems to keep within Bevy's 16-param cap.
            }
            IntakeButtonAction::ConfirmConsentAndStart => {
                if safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno
                    && !consent.expanded_hypno_acknowledged
                {
                    consent.status_message = Some(
                        "Please acknowledge the Tier 3 Expanded Hypno PSE warning before starting."
                            .to_string(),
                    );
                    continue;
                }
                if session_defaults.gaze_punishment == GazePunishmentMode::Painful
                    && !consent.painful_punishment_acknowledged
                {
                    consent.status_message = Some(
                        "Please acknowledge the Painful Look-Away Mode warning (and verify your Intiface Cap) before starting."
                            .to_string(),
                    );
                    continue;
                }

                // Best-effort save updated user preferences offline (without saving media paths).
                if let Some(path) = profile_path.0.as_deref() {
                    let existing_intiface = UserProfile::load_from_path(path)
                        .map(|p| p.intiface)
                        .unwrap_or_default();
                    let profile = UserProfile {
                        safety: safety.clone(),
                        comfort: comfort.clone(),
                        session_defaults: session_defaults.clone(),
                        privacy: privacy.clone(),
                        intiface: existing_intiface,
                    };
                    if let Err(err) = profile.save_to_path(path) {
                        warn!(
                            target: "comply::visuals",
                            error = %err,
                            "Could not persist updated profile.toml (continuing in-memory)"
                        );
                    }
                }

                if browser.selected_is_web_video {
                    let name = browser
                        .selected_file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "local_video.mp4".to_string());
                    if let Some(object_url) = browser.create_web_video_object_url() {
                        if let Some(mode) = events.media_mode.as_deref_mut() {
                            *mode = SessionMediaMode::AttachedMedia;
                        }
                        info!(
                            target: "comply::visuals",
                            file = %name,
                            sidecars = browser.attached_sidecars.len(),
                            visualizer = visualizer.mode.label(),
                            tier = ?safety.photosensitivity_tier,
                            "Consent confirmed — loading browser ObjectURL video and starting session"
                        );
                        if let Some(writer) = events.load_web_video.as_mut() {
                            writer.write(LoadWebVideoCommand {
                                name,
                                object_url,
                                autoplay: true,
                            });
                        }
                        if !browser.attached_sidecars.is_empty()
                            && let Some(writer) = events.load_memory_sidecar.as_mut()
                        {
                            writer.write(LoadMemorySidecarCommand {
                                files: browser.attached_sidecars.clone(),
                            });
                        }
                    } else {
                        consent.status_message = Some(
                            "Selected browser video handle is missing; please re-select the video file."
                                .to_string(),
                        );
                        continue;
                    }
                } else if let Some(audio_bytes) = browser.selected_audio_bytes.clone() {
                    let name = browser
                        .selected_file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "local_audio".to_string());
                    if let Some(mode) = events.media_mode.as_deref_mut() {
                        *mode = SessionMediaMode::AttachedMedia;
                    }
                    info!(
                        target: "comply::visuals",
                        file = %name,
                        bytes = audio_bytes.len(),
                        sidecars = browser.attached_sidecars.len(),
                        visualizer = visualizer.mode.label(),
                        tier = ?safety.photosensitivity_tier,
                        "Consent confirmed — loading client-side RAM audio and starting session"
                    );
                    if let Some(writer) = events.load_memory_audio.as_mut() {
                        writer.write(LoadMemoryAudioCommand {
                            name,
                            bytes: audio_bytes,
                            autoplay: true,
                        });
                    }
                    if !browser.attached_sidecars.is_empty()
                        && let Some(writer) = events.load_memory_sidecar.as_mut()
                    {
                        writer.write(LoadMemorySidecarCommand {
                            files: browser.attached_sidecars.clone(),
                        });
                    }
                } else if let Some(selected_path) = browser.selected_file.clone() {
                    if let Some(mode) = events.media_mode.as_deref_mut() {
                        *mode = SessionMediaMode::AttachedMedia;
                    }
                    info!(
                        target: "comply::visuals",
                        file = %selected_path.display(),
                        visualizer = visualizer.mode.label(),
                        tier = ?safety.photosensitivity_tier,
                        "Consent confirmed — loading media and starting session"
                    );
                    events.load_media.write(LoadMediaCommand {
                        path: selected_path,
                        autoplay: true,
                    });
                    if !browser.attached_sidecars.is_empty()
                        && let Some(writer) = events.load_memory_sidecar.as_mut()
                    {
                        writer.write(LoadMemorySidecarCommand {
                            files: browser.attached_sidecars.clone(),
                        });
                    }
                } else {
                    if let Some(mode) = events.media_mode.as_deref_mut() {
                        *mode = SessionMediaMode::OpenEndedNoMedia;
                    }
                    if let Some(writer) = events.transport.as_mut() {
                        writer.write(MediaTransportCommand::Unload);
                    }
                    if !browser.attached_sidecars.is_empty()
                        && let Some(writer) = events.load_memory_sidecar.as_mut()
                    {
                        writer.write(LoadMemorySidecarCommand {
                            files: browser.attached_sidecars.clone(),
                        });
                    }
                    info!(
                        target: "comply::visuals",
                        visualizer = visualizer.mode.label(),
                        tier = ?safety.photosensitivity_tier,
                        "Consent confirmed — starting media-free Open-Ended Mode (exit via Safeword)"
                    );
                }
                if let Some(writer) = events.sfx.as_mut() {
                    writer.write(ChamberSfxEvent::new(ChamberSfxKind::ReceptionDoorUnlock));
                }
                events
                    .transition
                    .write(RequestSessionTransition::to(SessionState::LockInSequence));
            }
        }
    }
}

pub fn handle_intake_mic_breath_toggle(
    mut interactions: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    mut mic_cfg: Option<ResMut<MicBreathSyncConfig>>,
    mut comfort: ResMut<ComfortConfig>,
    mut intiface: Option<ResMut<IntifaceConfig>>,
    mut intiface_ctrl: Option<MessageWriter<IntifaceControlEvent>>,
    mut designation: Option<ResMut<SessionDesignationConfig>>,
    mut consent: ResMut<IntakeConsentState>,
    mut clipboard_state: Option<ResMut<crate::reception::ReceptionClipboardState>>,
) {
    for (interaction, action) in &mut interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::RecenterClipboard => {
                if let Some(cs) = clipboard_state.as_deref_mut() {
                    cs.recenter();
                    consent.status_message =
                        Some("Clipboard re-centered to reading pose.".to_string());
                }
            }
            IntakeButtonAction::CycleSessionDesignation => {
                if let Some(d) = designation.as_deref_mut() {
                    d.cycle_preset();
                    consent.status_message = Some(format!(
                        "Session Designation (RAM-only, never saved to disk): {}",
                        d.ui_label()
                    ));
                }
            }
            IntakeButtonAction::ToggleMicBreathSync => {
                if let Some(cfg) = mic_cfg.as_deref_mut() {
                    cfg.enabled = !cfg.enabled;
                    consent.status_message = Some(if cfg.enabled {
                        format!("Mic Breath Sync enabled (4-8 BPM). {MIC_BREATH_PRIVACY_NOTE}")
                    } else {
                        "Mic Breath Sync disabled (using timed breathing pacer).".to_string()
                    });
                }
            }
            IntakeButtonAction::CycleStereoDesktopMode => {
                comfort.stereo_desktop_mode = comfort.stereo_desktop_mode.next();
                consent.status_message = Some(format!(
                    "3D Glasses output: {} (F9 toggle, [ / ] IPD {:.0}mm, F10 swap eyes, F11 fullscreen)",
                    comfort.stereo_desktop_mode.label(),
                    comfort.ipd_mm,
                ));
            }
            IntakeButtonAction::CycleVrMirrorMode => {
                comfort.vr_mirror_mode = comfort.vr_mirror_mode.next();
                consent.status_message = Some(format!(
                    "OpenXR VR desktop mirror: {} ([F8] cycle mode, [F7] framing, [F11] fullscreen)",
                    comfort.vr_mirror_mode.label(),
                ));
            }
            IntakeButtonAction::ToggleVrMirrorFraming => {
                comfort.vr_mirror_framing = comfort.vr_mirror_framing.toggle();
                consent.status_message = Some(format!(
                    "OpenXR VR desktop mirror framing: {} ([F7] toggle)",
                    comfort.vr_mirror_framing.label(),
                ));
            }
            IntakeButtonAction::ToggleElasticRestraintHaptics => {
                comfort.enable_elastic_restraint_haptics =
                    !comfort.enable_elastic_restraint_haptics;
                consent.status_message = Some(if comfort.enable_elastic_restraint_haptics {
                    format!(
                        "Elastic restraint pull-back haptics enabled (0% at rest, full stretch {:.2}m).",
                        comfort.restraint_max_stretch_m
                    )
                } else {
                    "Elastic restraint pull-back haptics disabled (visual tethers remain active)."
                        .to_string()
                });
            }
            IntakeButtonAction::ToggleIntiface => {
                if let Some(cfg) = intiface.as_deref_mut() {
                    cfg.enabled = !cfg.enabled;
                    consent.status_message = Some(if cfg.enabled {
                        format!(
                            "Intiface Central enabled ({}, cap {}%). Start Intiface Central to connect.",
                            cfg.endpoint,
                            (cfg.max_intensity_cap * 100.0).round() as u32
                        )
                    } else {
                        "Intiface Central disabled (external haptics stopped).".to_string()
                    });
                }
            }
            IntakeButtonAction::IntifaceScan => {
                if let Some(writer) = intiface_ctrl.as_mut() {
                    writer.write(IntifaceControlEvent::StartScan);
                    consent.status_message =
                        Some("Requested Intiface Central device scan...".to_string());
                }
            }
            IntakeButtonAction::IntifaceTestPulse => {
                if let Some(writer) = intiface_ctrl.as_mut() {
                    writer.write(IntifaceControlEvent::TestPulse);
                    consent.status_message =
                        Some("Sent gentle 25% Intiface test pulse (350ms).".to_string());
                }
            }
            IntakeButtonAction::CycleIntifaceDriveMode => {
                if let Some(cfg) = intiface.as_deref_mut() {
                    cfg.drive_mode = cfg.drive_mode.next();
                    consent.status_message = Some(format!(
                        "Intiface haptic drive mode: {}",
                        cfg.drive_mode.label()
                    ));
                }
            }
            IntakeButtonAction::IntifaceCapDown => {
                if let Some(cfg) = intiface.as_deref_mut() {
                    cfg.step_cap(-0.05);
                }
            }
            IntakeButtonAction::IntifaceCapUp => {
                if let Some(cfg) = intiface.as_deref_mut() {
                    cfg.step_cap(0.05);
                }
            }
            _ => {}
        }
    }
}

/// Persists the sanitized `[intiface]` configuration (never device names) into `profile.toml`
/// when a consented session enters `LockInSequence`.
pub fn persist_intiface_config_in_profile(
    profile_path: Option<Res<ProfilePath>>,
    intiface: Option<Res<IntifaceConfig>>,
) {
    let Some(path) = profile_path.as_deref().and_then(|p| p.0.as_deref()) else {
        return;
    };
    let Some(cfg) = intiface.as_deref() else {
        return;
    };
    if let Ok(mut profile) = UserProfile::load_from_path(path) {
        profile.intiface = cfg.clone().sanitized();
        if let Err(err) = profile.save_to_path(path) {
            warn!(
                target: "comply::visuals",
                error = %err,
                "Could not persist [intiface] config in profile.toml"
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn refresh_intake_lobby_labels(
    browser: Res<LocalFileBrowserState>,
    video_projection: Res<VideoProjectionConfig>,
    visualizer: Res<VisualizerConfig>,
    ambience: Option<Res<ChamberAmbienceConfig>>,
    mantra_bank: Option<Res<UserMantraBank>>,
    mic_breath: Option<Res<MicBreathSyncConfig>>,
    safety: Res<SafetyConfig>,
    comfort: Res<ComfortConfig>,
    session_defaults: Res<SessionDefaults>,
    calibration: Res<PostureCalibration>,
    consent: Res<IntakeConsentState>,
    mut labels: Query<(&IntakeLabel, &mut Text)>,
) {
    let visible = browser.visible_entries();

    for (tag, mut text) in &mut labels {
        let updated = match *tag {
            IntakeLabel::SelectedFile => match &browser.selected_file {
                Some(path) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    if browser.selected_is_web_video {
                        format!("Selected: {name} (Local Browser Video)")
                    } else if browser.selected_audio_bytes.is_some() {
                        format!("Selected: {name} (Local Browser RAM)")
                    } else {
                        format!("Selected: {name}")
                    }
                }
                None => "Selected: None (Open-Ended Mode — Visuals, Mantras & Chamber Synth)"
                    .to_string(),
            },
            IntakeLabel::AttachedSidecar => {
                format!("Sidecar: {}", browser.sidecar_summary())
            }
            IntakeLabel::CurrentDirectory => {
                if browser.viewing_drives {
                    "Folder: Drives / Storage Devices".to_string()
                } else {
                    format!("Folder: {}", browser.current_dir.display())
                }
            }
            IntakeLabel::PageIndicator => {
                format!("Page {} / {}", browser.page + 1, browser.total_pages())
            }
            IntakeLabel::BrowserRowText(idx) => match visible.get(idx) {
                Some(entry) => match entry.kind {
                    BrowserEntryKind::Drive => format!("[DRIVE] {}", entry.name),
                    BrowserEntryKind::Directory => format!("[DIR]  {}", entry.name),
                    BrowserEntryKind::MediaFile => format!("[MEDIA] {}", entry.name),
                },
                None => "—".to_string(),
            },
            IntakeLabel::VideoProjectionValue => {
                let tag = if video_projection.auto_detected {
                    "Auto"
                } else {
                    "Manual"
                };
                format!(
                    "Video: {} ({tag})",
                    video_projection.spec.projection.label()
                )
            }
            IntakeLabel::VideoStereoValue => {
                format!("Stereo: {}", video_projection.spec.stereo.label())
            }
            IntakeLabel::VisualizerValue => {
                format!("Visualizer: {}", visualizer.mode.label())
            }
            IntakeLabel::VisualizerPaletteValue => {
                format!("Palette: {}", visualizer.palette.label())
            }
            IntakeLabel::VisualizerDirectionValue => {
                if visualizer.spiral_inward {
                    "Flow: Inward".to_string()
                } else {
                    "Flow: Outward".to_string()
                }
            }
            IntakeLabel::EnvironmentValue => format!(
                "Environment: {}",
                environment_display_name(&session_defaults.environment)
            ),
            IntakeLabel::ConditioningModeValue => match session_defaults.conditioning_mode {
                ConditioningMode::ActiveResistance => "Mode: Active Resistance".to_string(),
                ConditioningMode::PassiveSurrender => "Mode: Passive Surrender".to_string(),
            },
            IntakeLabel::UnreliableRealityValue => format!(
                "Reality Drift: {}",
                session_defaults.unreliable_reality.label()
            ),
            IntakeLabel::FocusLockValue => {
                format!("Focus Lock: {}", session_defaults.focus_lock.label())
            }
            IntakeLabel::GazePunishmentValue => {
                format!(
                    "Gaze Enforcement: {}",
                    session_defaults.gaze_punishment.label()
                )
            }
            IntakeLabel::PainfulPunishmentAckText => {
                if session_defaults.gaze_punishment == GazePunishmentMode::Painful {
                    if consent.painful_punishment_acknowledged {
                        "[X] I consent to Painful Harsh Look-Away Aversion (1.8-3.6 kHz audio, glare & max-cap haptics)"
                            .to_string()
                    } else {
                        "[ ] Click to confirm consent for Painful Harsh Aversion (check Intiface Cap first!)"
                            .to_string()
                    }
                } else {
                    "[OK] Painful Harsh Aversion not active (no extra consent needed)".to_string()
                }
            }
            IntakeLabel::PauseOnLookAwayValue => format!(
                "Pause Media on Look-Away: {}",
                if session_defaults.pause_media_on_look_away {
                    "On"
                } else {
                    "Off"
                }
            ),
            IntakeLabel::GazePunishmentIntifaceValue => format!(
                "Intiface Look-Away Mode: {}",
                session_defaults.gaze_punishment_intiface_mode.label()
            ),
            IntakeLabel::NodComplianceValue => {
                format!("Nod Prompts: {}", session_defaults.nod_compliance.label())
            }
            IntakeLabel::MindDrainValue => {
                format!("Mind Drain: {}", session_defaults.mind_drain.label())
            }
            IntakeLabel::FractionationValue => {
                format!("Fractionation: {}", session_defaults.fractionation.label())
            }
            IntakeLabel::CognitiveOverloadValue => {
                format!(
                    "Split-Mind Overload: {}",
                    session_defaults.cognitive_overload.label()
                )
            }
            IntakeLabel::SessionDesignationValue => continue,
            IntakeLabel::EndBehaviorValue => match session_defaults.end_behavior {
                EndBehavior::Aftercare => "End Behavior: Aftercare Awakening".to_string(),
                EndBehavior::SleepFade => "End Behavior: Sleep Fade-Out".to_string(),
            },
            IntakeLabel::SafetyTierValue => {
                format!(
                    "Safety: {}",
                    photosensitivity_tier_label(safety.photosensitivity_tier)
                )
            }
            IntakeLabel::SafetyTierNotice => {
                photosensitivity_tier_notice(safety.photosensitivity_tier).to_string()
            }
            IntakeLabel::ExpandedAckText => {
                if safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno {
                    if consent.expanded_hypno_acknowledged {
                        "[X] I acknowledge the Tier 3 Expanded Hypno PSE warning".to_string()
                    } else {
                        "[ ] Click to acknowledge Tier 3 Expanded Hypno PSE warning".to_string()
                    }
                } else {
                    "[OK] Safe PSE tier active (no extra warning needed)".to_string()
                }
            }
            IntakeLabel::PostureModeValue => match comfort.default_posture {
                PostureMode::Reclined => "Posture: Reclined".to_string(),
                PostureMode::Upright => "Posture: Upright".to_string(),
            },
            IntakeLabel::CalibrationStatus => {
                if calibration.calibrated {
                    format!(
                        "Posture calibrated ({:?}, visor {:.1}m)",
                        calibration.active_mode, calibration.visor_distance_m
                    )
                } else {
                    "Posture: Default (click Calibrate Posture or press C)".to_string()
                }
            }
            IntakeLabel::ChamberHumValue => {
                let on = ambience.as_ref().map(|a| a.hum_enabled).unwrap_or(true);
                if on {
                    "Hum: On (-6 dB)".to_string()
                } else {
                    "Hum: Off".to_string()
                }
            }
            IntakeLabel::NoiseBedValue => {
                let label = ambience
                    .as_ref()
                    .map(|a| a.noise_mode.label())
                    .unwrap_or("Off");
                format!("Noise: {label}")
            }
            IntakeLabel::BinauralBeatValue => {
                let label = ambience
                    .as_ref()
                    .map(|a| a.binaural_preset.label())
                    .unwrap_or("Off");
                format!("Beat: {label}")
            }
            IntakeLabel::SynthGainValue => {
                let pct = ambience
                    .as_ref()
                    .map(|a| (a.synth_gain * 100.0).round() as u32)
                    .unwrap_or(20);
                format!("Synth Bed Gain: {pct}%")
            }
            IntakeLabel::MantraBankValue => {
                let label = mantra_bank
                    .as_ref()
                    .map(|b| b.preset.label())
                    .unwrap_or("Off");
                format!("Mantras: {label}")
            }
            IntakeLabel::MantraStyleValue => {
                let label = mantra_bank
                    .as_ref()
                    .map(|b| b.style.label())
                    .unwrap_or("Soft Drift");
                format!("Text: {label}")
            }
            IntakeLabel::MicBreathSyncValue => {
                let on = mic_breath.as_ref().is_some_and(|m| m.enabled);
                if on {
                    "Mic Breath Sync (Exp): On (4-8 BPM)".to_string()
                } else {
                    "Mic Breath Sync (Exp): Off".to_string()
                }
            }
            IntakeLabel::StereoDesktopModeValue => {
                format!("3D Glasses: {} [F9]", comfort.stereo_desktop_mode.label())
            }
            IntakeLabel::VrMirrorModeValue => {
                format!("VR Mirror: {} [F8]", comfort.vr_mirror_mode.label())
            }
            IntakeLabel::VrMirrorFramingValue => {
                format!("Framing: {} [F7]", comfort.vr_mirror_framing.label())
            }
            IntakeLabel::ElasticRestraintHapticsValue => {
                if comfort.enable_elastic_restraint_haptics {
                    format!(
                        "Elastic Pull Haptics: On ({:.2}m)",
                        comfort.restraint_max_stretch_m
                    )
                } else {
                    "Elastic Pull Haptics: Off".to_string()
                }
            }
            IntakeLabel::ArmrestAlignButton
            | IntakeLabel::ArmrestPreviewToggle
            | IntakeLabel::ArmrestSummaryValue
            | IntakeLabel::IntifaceToggleValue
            | IntakeLabel::IntifaceDriveValue
            | IntakeLabel::IntifaceCapValue
            | IntakeLabel::IntifaceStatusValue
            | IntakeLabel::PhoticWaiverAckText
            | IntakeLabel::PhoticUnlockButtonText
            | IntakeLabel::PhoticToggleValue
            | IntakeLabel::PhoticProgramValue
            | IntakeLabel::PhoticModeValue
            | IntakeLabel::PhoticVisorStyleValue
            | IntakeLabel::PhoticWaveformValue
            | IntakeLabel::PhoticBinauralLockValue
            | IntakeLabel::PhoticPeripheralBlockValue
            | IntakeLabel::PhoticBrightnessValue
            | IntakeLabel::PhoticHzValue
            | IntakeLabel::PhoticCautionNotice
            | IntakeLabel::MastheadDesignationBadge
            | IntakeLabel::SectionModulesHeader
            | IntakeLabel::SectionHardwareHeader
            | IntakeLabel::SectionPhoticHeader
            | IntakeLabel::ChecklistMediaStatus
            | IntakeLabel::ChecklistSafetyStatus
            | IntakeLabel::WizardWelcomeSummary
            | IntakeLabel::WizardStepPill(_)
            | IntakeLabel::WizardBackLabel
            | IntakeLabel::WizardNextLabel
            | IntakeLabel::WizardModulesTabProtocols
            | IntakeLabel::WizardModulesTabHardware
            | IntakeLabel::StepModulesPainfulNote
            | IntakeLabel::DossierMediaSummary
            | IntakeLabel::DossierChamberSummary
            | IntakeLabel::DossierFitSummary
            | IntakeLabel::DossierProtocolsSummary
            | IntakeLabel::DossierPainfulCapHint
            | IntakeLabel::CopyCliArgumentsLabel => continue,
            IntakeLabel::SafewordSummary => format!(
                "SAFEWORD ACTIVE: Both Menu + Triggers ({}ms), [Shift+Backspace], Double-Tap [Bksp]/[Esc], or Top-Right Button.",
                safety.safeword_hold_ms
            ),
            IntakeLabel::StartButtonLabel => {
                if safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno
                    && !consent.expanded_hypno_acknowledged
                {
                    "Acknowledge Tier 3 Notice to Sign In".to_string()
                } else if session_defaults.gaze_punishment == GazePunishmentMode::Painful
                    && !consent.painful_punishment_acknowledged
                {
                    "Confirm Painful Aversion Consent to Sign In".to_string()
                } else if browser.selected_file.is_none() {
                    "Sign Check-In & Enter Chamber (Open-Ended)".to_string()
                } else {
                    "Sign Check-In & Enter Chamber".to_string()
                }
            }
            IntakeLabel::StatusLine => consent
                .status_message
                .clone()
                .or_else(|| browser.last_error.clone())
                .unwrap_or_else(|| {
                    "Ready. Use [PgDn] / [Alt+Right] or click Continue -> to advance check-in."
                        .to_string()
                }),
        };

        if text.0 != updated {
            text.0 = updated;
        }
    }
}

/// Surfaces decoder errors (`MediaSessionHandle.last_error`) and active video backend capability
/// in `IntakeLabel::StatusLine` without stale FFmpeg setup hints when Media Foundation is active.
pub fn refresh_intake_media_status_line(
    browser: Res<LocalFileBrowserState>,
    consent: Res<IntakeConsentState>,
    media_session: Option<Res<MediaSessionHandle>>,
    backend_info: Option<Res<comply_media::ActiveVideoBackendInfo>>,
    mut labels: Query<(&IntakeLabel, &mut Text)>,
) {
    let desired = if let Some(err) = media_session.as_ref().and_then(|s| s.last_error.as_deref()) {
        format!("Media error: {err}")
    } else if consent.status_message.is_some() || browser.last_error.is_some() {
        return;
    } else if let Some(info) = backend_info.as_deref() {
        let backend_label = info
            .active_backend
            .as_deref()
            .unwrap_or_else(|| comply_media::active_video_backend_summary(info.preference));
        if media_session.as_ref().is_some_and(|s| s.kind.is_video()) {
            format!("Ready — Video decoder active: {backend_label}.")
        } else {
            format!("Ready ({backend_label}). Attach local media or proceed in Open-Ended Mode.")
        }
    } else {
        return;
    };

    for (tag, mut text) in &mut labels {
        if *tag == IntakeLabel::StatusLine && text.0 != desired {
            text.0 = desired.clone();
        }
    }
}

/// Refreshes Intiface Central & RAM-only Designation labels in the Reception Lounge without exceeding Bevy's 16-param system cap.
pub fn refresh_intake_intiface_labels(
    intiface_cfg: Option<Res<IntifaceConfig>>,
    intiface_status: Option<Res<IntifaceStatusSnapshot>>,
    designation: Option<Res<SessionDesignationConfig>>,
    mut labels: Query<(&IntakeLabel, &mut Text)>,
) {
    let default_cfg = IntifaceConfig::default();
    let cfg = intiface_cfg.as_deref().unwrap_or(&default_cfg);
    let default_st = IntifaceStatusSnapshot::default();
    let st = intiface_status.as_deref().unwrap_or(&default_st);
    let desig_label = designation
        .as_deref()
        .map(|d| d.ui_label())
        .unwrap_or_else(|| "Auto (Chamber)".to_string());

    for (tag, mut text) in &mut labels {
        let updated = match *tag {
            IntakeLabel::SessionDesignationValue => format!("Designation (RAM): {desig_label}"),
            IntakeLabel::IntifaceToggleValue => match st.state {
                IntifaceConnectionState::Disabled => "Intiface: Off".to_string(),
                IntifaceConnectionState::Connecting => "Intiface: Connecting...".to_string(),
                IntifaceConnectionState::Connected => {
                    format!("Intiface: On ({} dev)", st.connected_device_count)
                }
                IntifaceConnectionState::Disconnected | IntifaceConnectionState::Error => {
                    if cfg.enabled {
                        "Intiface: Waiting".to_string()
                    } else {
                        "Intiface: Off".to_string()
                    }
                }
            },
            IntakeLabel::IntifaceDriveValue => format!("Drive: {}", cfg.drive_mode.label()),
            IntakeLabel::IntifaceCapValue => {
                format!("Cap: {}%", (cfg.max_intensity_cap * 100.0).round() as u32)
            }
            IntakeLabel::IntifaceStatusValue => {
                if !cfg.enabled {
                    format!("Intiface Central: Off (localhost {})", cfg.endpoint)
                } else if st.state == IntifaceConnectionState::Connected {
                    if st.device_summary.is_empty() {
                        format!(
                            "Intiface Connected ({}) — click Scan to discover devices",
                            st.server_name.as_deref().unwrap_or("Local")
                        )
                    } else {
                        format!("Intiface Devices (RAM-only): {}", st.device_summary)
                    }
                } else if let Some(err) = st.last_error.as_deref() {
                    format!("Intiface: {err}")
                } else {
                    format!("Intiface: Connecting to {}...", cfg.endpoint)
                }
            }
            _ => continue,
        };
        if text.0 != updated {
            text.0 = updated;
        }
    }
}

/// Handles the two-step session-scoped PSE medical waiver (`1.5s` hold-to-unlock) and opt-in
/// Flashing Entrainment Headset controls in `IntakeLobby` (`FEAT-31`).
#[allow(clippy::too_many_arguments)]
/// Bundled read-only ECS resources required to serialize the active Reception configuration
/// into direct-launch CLI arguments (`FEAT-61`).
#[derive(SystemParam)]
pub struct CliExportReadParams<'w> {
    pub browser: Res<'w, LocalFileBrowserState>,
    pub video_projection: Option<Res<'w, VideoProjectionConfig>>,
    pub session_defaults: Res<'w, SessionDefaults>,
    pub safety: Res<'w, SafetyConfig>,
    pub comfort: Res<'w, ComfortConfig>,
    pub visualizer: Option<Res<'w, VisualizerConfig>>,
    pub ambience: Option<Res<'w, ChamberAmbienceConfig>>,
    pub mantra_bank: Option<Res<'w, UserMantraBank>>,
    pub mic_breath: Option<Res<'w, MicBreathSyncConfig>>,
    pub intiface: Option<Res<'w, IntifaceConfig>>,
    pub designation: Option<Res<'w, SessionDesignationConfig>>,
    pub photic_cfg: Option<Res<'w, EntrainmentHeadsetConfig>>,
    pub photic_unlock: Option<Res<'w, EntrainmentUnlockState>>,
    pub backend: Option<Res<'w, XrBackendMode>>,
}

/// Copies shell-safe CLI arguments (or URL query parameters on WASM) for launching this session
/// directly from Step 6 Sign-Off without repeating the intake form (`FEAT-61`).
pub fn handle_intake_copy_cli_arguments(
    time: Option<Res<Time>>,
    interactions: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    params: CliExportReadParams<'_>,
    mut consent: ResMut<IntakeConsentState>,
    clipboard: Option<Res<CliClipboardSink>>,
    mut labels: Query<(&IntakeLabel, &mut Text)>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);
    consent.copy_args_feedback_secs = (consent.copy_args_feedback_secs - dt).max(0.0);

    let mut copy_pressed = false;
    for (interaction, action) in &interactions {
        if *interaction == Interaction::Pressed && *action == IntakeButtonAction::CopyCliArguments {
            copy_pressed = true;
        }
    }

    if copy_pressed {
        let is_desktop = params
            .backend
            .as_deref()
            .is_none_or(|b| *b != XrBackendMode::OpenXr)
            || params.comfort.stereo_desktop_mode.is_active();
        let vp_spec = params
            .video_projection
            .as_deref()
            .map(|v| v.spec)
            .unwrap_or_default();
        let selected_is_video = crate::reception::is_selected_file_video(&params.browser);
        let photic_active = params
            .photic_unlock
            .as_deref()
            .is_some_and(|u| u.unlocked_for_session)
            && params.photic_cfg.as_deref().is_some_and(|c| c.enabled);

        let snap = CliExportSnapshot {
            is_desktop,
            stereo_desktop_mode: params.comfort.stereo_desktop_mode,
            swap_stereo_eyes: params.comfort.swap_stereo_eyes,
            vr_mirror_mode: params.comfort.vr_mirror_mode,
            vr_mirror_framing: params.comfort.vr_mirror_framing,
            ipd_mm: params.comfort.ipd_mm,
            restraint_max_stretch_m: params.comfort.restraint_max_stretch_m,
            armrest_half_width_m: params.comfort.armrest_half_width_m,
            armrest_height_m: params.comfort.armrest_height_m,
            armrest_forward_z_m: params.comfort.armrest_forward_z_m,
            selected_file: params.browser.selected_file.clone(),
            selected_is_video,
            video_projection: vp_spec.projection,
            video_stereo: vp_spec.stereo,
            environment: params.session_defaults.environment.clone(),
            visualizer_mode: params
                .visualizer
                .as_deref()
                .map(|v| v.mode.slug().to_string())
                .unwrap_or_else(|| params.session_defaults.visualizer_mode.clone()),
            visualizer_palette: params
                .visualizer
                .as_deref()
                .map(|v| v.palette.slug().to_string())
                .unwrap_or_else(|| params.session_defaults.visualizer_palette.clone()),
            spiral_inward: params
                .visualizer
                .as_deref()
                .map(|v| v.spiral_inward)
                .unwrap_or(params.session_defaults.spiral_inward),
            conditioning_mode: params.session_defaults.conditioning_mode,
            end_behavior: params.session_defaults.end_behavior,
            posture: params.comfort.default_posture,
            unreliable_reality: params.session_defaults.unreliable_reality,
            focus_lock: params.session_defaults.focus_lock,
            mind_drain: params.session_defaults.mind_drain,
            fractionation: params.session_defaults.fractionation,
            nod_compliance: params.session_defaults.nod_compliance,
            cognitive_overload: params.session_defaults.cognitive_overload,
            gaze_punishment: params.session_defaults.gaze_punishment,
            pause_media_on_look_away: params.session_defaults.pause_media_on_look_away,
            gaze_punishment_intiface_mode: params.session_defaults.gaze_punishment_intiface_mode,
            chamber_hum_enabled: params
                .ambience
                .as_deref()
                .map(|a| a.hum_enabled)
                .unwrap_or(true),
            noise_bed: params
                .ambience
                .as_deref()
                .map(|a| a.noise_mode)
                .unwrap_or_default(),
            binaural_preset: params
                .ambience
                .as_deref()
                .map(|a| a.binaural_preset)
                .unwrap_or_default(),
            synth_gain: params
                .ambience
                .as_deref()
                .map(|a| a.synth_gain)
                .unwrap_or(0.20),
            mantra_preset: params
                .mantra_bank
                .as_deref()
                .map(|m| m.preset)
                .unwrap_or_default(),
            mantra_style: params
                .mantra_bank
                .as_deref()
                .map(|m| m.style)
                .unwrap_or_default(),
            mic_breath_enabled: params.mic_breath.as_deref().is_some_and(|m| m.enabled),
            intiface_enabled: params.intiface.as_deref().is_some_and(|i| i.enabled),
            intiface_endpoint: params
                .intiface
                .as_deref()
                .map(|i| i.endpoint.clone())
                .unwrap_or_else(|| comply_safety::DEFAULT_INTIFACE_ENDPOINT.to_string()),
            intiface_drive_mode: params
                .intiface
                .as_deref()
                .map(|i| i.drive_mode)
                .unwrap_or_default(),
            intiface_max_intensity: params
                .intiface
                .as_deref()
                .map(|i| i.max_intensity_cap)
                .unwrap_or(0.75),
            elastic_restraint_haptics: params.comfort.enable_elastic_restraint_haptics,
            session_designation: params
                .designation
                .as_deref()
                .map(|d| d.designation.clone())
                .filter(|s| !s.trim().is_empty()),
            photosensitivity_tier: params.safety.photosensitivity_tier,
            expanded_hypno_acknowledged: consent.expanded_hypno_acknowledged,
            painful_punishment_acknowledged: consent.painful_punishment_acknowledged,
            photic_headset_active: photic_active,
        };

        let export = format_session_cli_args(&snap);
        let payload = if cfg!(target_arch = "wasm32") {
            &export.query_string
        } else {
            &export.args_string
        };

        let default_sink = CliClipboardSink::default();
        let sink = clipboard.as_deref().unwrap_or(&default_sink);
        match sink.write_text(payload) {
            Ok(()) => {
                consent.copy_args_feedback_secs = 2.0;
                let mut notes = Vec::new();
                if export.excluded_ram_only_photic {
                    notes.push(
                        "Flashing Entrainment Headset omitted (PSE waiver stays RAM-only and must be unlocked in-session)".to_string(),
                    );
                }
                if !export.missing_consent_gates.is_empty() {
                    notes.push(format!(
                        "--skip-intake omitted until {} consent box(es) are checked",
                        export.missing_consent_gates.join(" + ")
                    ));
                }
                let prefix = if cfg!(target_arch = "wasm32") {
                    "Copied launch URL params"
                } else {
                    "Copied CLI args"
                };
                consent.status_message = Some(if notes.is_empty() {
                    format!("{prefix}: {payload}")
                } else {
                    format!("{prefix} ({}) — {payload}", notes.join("; "))
                });
            }
            Err(err) => {
                consent.status_message =
                    Some(format!("Could not copy CLI arguments to clipboard: {err}"));
            }
        }
    }

    let desired_label = if consent.copy_args_feedback_secs > 0.0 {
        if cfg!(target_arch = "wasm32") {
            "Copied URL Params!"
        } else {
            "Copied CLI Args!"
        }
    } else if cfg!(target_arch = "wasm32") {
        "Copy Launch URL Params"
    } else {
        "Copy CLI Arguments"
    };
    for (tag, mut text) in &mut labels {
        if *tag == IntakeLabel::CopyCliArgumentsLabel && text.0 != desired_label {
            text.0 = desired_label.to_string();
        }
    }
}

pub fn handle_intake_photic_controls(
    time: Res<Time>,
    changed_interactions: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    all_buttons: Query<(Entity, &Interaction, &IntakeButtonAction)>,
    stereo_cursor: Option<Res<StereoUiCursorState>>,
    vr_pointer: Option<Res<VrUiPointerState>>,
    mut photic_cfg: Option<ResMut<EntrainmentHeadsetConfig>>,
    mut photic_unlock: Option<ResMut<EntrainmentUnlockState>>,
    mut consent: ResMut<IntakeConsentState>,
) {
    let (Some(cfg), Some(unlock)) = (photic_cfg.as_deref_mut(), photic_unlock.as_deref_mut())
    else {
        return;
    };

    for (interaction, action) in &changed_interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::TogglePhoticWaiverAck => {
                if unlock.waiver_acknowledged {
                    unlock.lock_and_reset();
                    cfg.enabled = false;
                    consent.status_message = Some(
                        "Flashing Entrainment Headset PSE waiver cleared and locked.".to_string(),
                    );
                } else {
                    unlock.waiver_acknowledged = true;
                    consent.status_message = Some(format!(
                        "PSE medical warning acknowledged. Now press and HOLD 'Hold {:.1}s to Unlock' to unlock for this session only.",
                        PHOTIC_HOLD_UNLOCK_SECS
                    ));
                }
            }
            IntakeButtonAction::TogglePhoticEnabled => {
                if !unlock.unlocked_for_session {
                    cfg.enabled = false;
                    consent.status_message = Some(
                        "Complete the 2-step PSE medical waiver (acknowledge + hold 1.5s) first."
                            .to_string(),
                    );
                } else {
                    cfg.enabled = !cfg.enabled;
                    consent.status_message = Some(if cfg.enabled {
                        format!(
                            "Flashing Entrainment Headset ARMED ({}, {}, {}% cap, 8s ramp-in; BYOM video stays PSE-damped).",
                            cfg.program.label(),
                            cfg.display_mode.label(),
                            (cfg.clamped_brightness() * 100.0).round() as u32
                        )
                    } else {
                        "Flashing Entrainment Headset disarmed.".to_string()
                    });
                }
            }
            IntakeButtonAction::CyclePhoticProgram => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.program = cfg.program.next();
                    consent.status_message =
                        Some(format!("Flashing Headset program: {}", cfg.program.label()));
                }
            }
            IntakeButtonAction::CyclePhoticDisplayMode => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.display_mode = cfg.display_mode.next();
                    consent.status_message = Some(format!(
                        "Flashing Headset optical mode: {}",
                        cfg.display_mode.label()
                    ));
                }
            }
            IntakeButtonAction::CyclePhoticVisorStyle => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.visor_style = cfg.visor_style.next();
                    consent.status_message = Some(format!(
                        "Entrainment Visor style: {} ({})",
                        cfg.visor_style.label(),
                        cfg.visor_style.short_description()
                    ));
                }
            }
            IntakeButtonAction::CyclePhoticWaveform => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.waveform = cfg.waveform.next();
                    consent.status_message = Some(format!(
                        "Flashing Headset waveform: {}",
                        cfg.waveform.label()
                    ));
                }
            }
            IntakeButtonAction::TogglePhoticBinauralLock => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.lock_to_binaural_beat = !cfg.lock_to_binaural_beat;
                    consent.status_message = Some(if cfg.lock_to_binaural_beat {
                        "Flashing Headset phase-locked to active Binaural Beat Hz (when enabled)."
                            .to_string()
                    } else {
                        "Flashing Headset running independent of Binaural Beat preset.".to_string()
                    });
                }
            }
            IntakeButtonAction::TogglePhoticPeripheralBlock => {
                if !unlock.unlocked_for_session {
                    consent.status_message = Some(
                        "Unlock the session-only PSE waiver before editing Flashing Headset settings."
                            .to_string(),
                    );
                } else {
                    cfg.block_peripheral_vision = !cfg.block_peripheral_vision;
                    consent.status_message = Some(if cfg.block_peripheral_vision {
                        "Entrainment Headset light-seal: Full Block (blocks vision outside visor)."
                            .to_string()
                    } else {
                        "Entrainment Headset light-seal: Open Frame (peripheral room visible)."
                            .to_string()
                    });
                }
            }
            IntakeButtonAction::PhoticBrightnessDown => {
                if unlock.unlocked_for_session {
                    cfg.step_brightness(-0.05);
                }
            }
            IntakeButtonAction::PhoticBrightnessUp => {
                if unlock.unlocked_for_session {
                    cfg.step_brightness(0.05);
                }
            }
            IntakeButtonAction::PhoticHzDown => {
                if unlock.unlocked_for_session {
                    cfg.program = EntrainmentProgram::CustomHz;
                    cfg.step_custom_hz(-0.5);
                }
            }
            IntakeButtonAction::PhoticHzUp => {
                if unlock.unlocked_for_session {
                    cfg.program = EntrainmentProgram::CustomHz;
                    cfg.step_custom_hz(0.5);
                }
            }
            _ => {}
        }
    }

    // Track continuous press on `HoldPhoticUnlock` across 2D desktop, SBS stereo UI, and VR laser
    // so holding for 1.5s unlocks the session-only waiver in every display mode.
    let holding_unlock = all_buttons.iter().any(|(entity, interaction, action)| {
        *action == IntakeButtonAction::HoldPhoticUnlock
            && (*interaction == Interaction::Pressed
                || stereo_cursor
                    .as_deref()
                    .is_some_and(|c| c.pressed_button == Some(entity))
                || vr_pointer
                    .as_deref()
                    .is_some_and(|p| p.pressed_button == Some(entity)))
    });
    if holding_unlock && !unlock.waiver_acknowledged && !unlock.unlocked_for_session {
        consent.status_message = Some(
            "Step 1 required: click '[ ] Acknowledge PSE Medical Warning' before holding Unlock."
                .to_string(),
        );
    }
    if unlock.tick_hold(holding_unlock, time.delta_secs()) {
        info!(
            target: "comply::visuals",
            "Session-only PSE waiver unlocked via deliberate 1.5s hold (RAM-only; never saved)"
        );
        consent.status_message = Some(
            "Flashing Entrainment Headset UNLOCKED for THIS SESSION ONLY (RAM-only; never saved to disk)."
                .to_string(),
        );
    }
}

/// Refreshes all Flashing Entrainment Headset UI labels in `IntakeLobby` (`FEAT-31`).
pub fn refresh_intake_photic_labels(
    photic_cfg: Option<Res<EntrainmentHeadsetConfig>>,
    photic_unlock: Option<Res<EntrainmentUnlockState>>,
    ambience: Option<Res<ChamberAmbienceConfig>>,
    mut labels: Query<(&IntakeLabel, &mut Text, &mut TextColor)>,
) {
    let default_cfg = EntrainmentHeadsetConfig::default();
    let cfg = photic_cfg.as_deref().unwrap_or(&default_cfg);
    let default_unlock = EntrainmentUnlockState::default();
    let unlock = photic_unlock.as_deref().unwrap_or(&default_unlock);
    let binaural_hz = ambience
        .as_deref()
        .and_then(|a| a.binaural_preset.beat_frequency_hz());
    let effective_hz = if cfg.lock_to_binaural_beat {
        binaural_hz.unwrap_or_else(|| cfg.program.target_hz(0.0, cfg.custom_hz))
    } else {
        cfg.program.target_hz(0.0, cfg.custom_hz)
    };
    let high_risk = cfg.is_high_risk_band(effective_hz);

    for (tag, mut text, mut color) in &mut labels {
        let updated = match *tag {
            IntakeLabel::PhoticWaiverAckText => {
                if unlock.waiver_acknowledged {
                    "[X] PSE Medical Warning Acknowledged".to_string()
                } else {
                    "[ ] Acknowledge PSE Medical Warning".to_string()
                }
            }
            IntakeLabel::PhoticUnlockButtonText => {
                if unlock.unlocked_for_session {
                    "UNLOCKED (This Session Only)".to_string()
                } else if unlock.hold_progress_secs > 0.01 {
                    format!(
                        "Holding... {:.0}% ({:.1}s / {:.1}s)",
                        unlock.hold_fraction() * 100.0,
                        unlock.hold_progress_secs,
                        PHOTIC_HOLD_UNLOCK_SECS
                    )
                } else {
                    format!("Hold {:.1}s to Unlock (Session)", PHOTIC_HOLD_UNLOCK_SECS)
                }
            }
            IntakeLabel::PhoticToggleValue => {
                if !unlock.unlocked_for_session {
                    "Visor: Locked".to_string()
                } else if cfg.enabled {
                    "Visor: ARMED (On)".to_string()
                } else {
                    "Visor: Unlocked (Off)".to_string()
                }
            }
            IntakeLabel::PhoticProgramValue => format!("Prog: {}", cfg.program.label()),
            IntakeLabel::PhoticModeValue => format!("Mode: {}", cfg.display_mode.label()),
            IntakeLabel::PhoticVisorStyleValue => {
                if !unlock.unlocked_for_session {
                    *color = TextColor(KIOSK_INK_MUTED);
                    format!("Visor Style: {} (Locked)", cfg.visor_style.label())
                } else {
                    *color = TextColor(KIOSK_INK_PRIMARY);
                    format!("Visor Style: {}", cfg.visor_style.label())
                }
            }
            IntakeLabel::PhoticWaveformValue => format!("Wave: {}", cfg.waveform.label()),
            IntakeLabel::PhoticBinauralLockValue => {
                if cfg.lock_to_binaural_beat {
                    if let Some(hz) = binaural_hz {
                        format!("Beat Lock: On ({hz:.1} Hz)")
                    } else {
                        "Beat Lock: On".to_string()
                    }
                } else {
                    "Beat Lock: Off".to_string()
                }
            }
            IntakeLabel::PhoticPeripheralBlockValue => {
                if !unlock.unlocked_for_session {
                    *color = TextColor(KIOSK_INK_MUTED);
                    "Visor Seal: Full Block (Locked)".to_string()
                } else if cfg.block_peripheral_vision {
                    *color = TextColor(KIOSK_INK_OK);
                    "Visor Seal: Full Block".to_string()
                } else {
                    *color = TextColor(KIOSK_INK_PRIMARY);
                    "Visor Seal: Open Frame".to_string()
                }
            }
            IntakeLabel::PhoticBrightnessValue => {
                format!(
                    "Bri: {}%",
                    (cfg.clamped_brightness() * 100.0).round() as u32
                )
            }
            IntakeLabel::PhoticHzValue => format!("{effective_hz:.1} Hz"),
            IntakeLabel::PhoticCautionNotice => {
                if !unlock.unlocked_for_session {
                    *color = TextColor(KIOSK_INK_MUTED);
                    "Locked (RAM-only waiver required each launch; BYOM video stays PSE-damped)."
                        .to_string()
                } else if high_risk {
                    *color = TextColor(KIOSK_INK_WARN);
                    format!(
                        "HIGH-SENSITIVITY CAUTION ({effective_hz:.1} Hz in 14-20 Hz peak PSE band): Saturated-Red Guard & 8s ramp-in active."
                    )
                } else if cfg.enabled {
                    *color = TextColor(KIOSK_INK_OK);
                    format!(
                        "ARMED at {effective_hz:.1} Hz ({}, {}, {}% cap, Saturated-Red Guard active, 0ms safeword cutoff).",
                        cfg.visor_style.label(),
                        cfg.display_mode.label(),
                        (cfg.clamped_brightness() * 100.0).round() as u32
                    )
                } else {
                    *color = TextColor(KIOSK_INK_PRIMARY);
                    "Unlocked for this session (RAM-only). Click 'Visor: Unlocked (Off)' to arm."
                        .to_string()
                }
            }
            _ => continue,
        };
        if text.0 != updated {
            text.0 = updated;
        }
    }
}

/// Handles smooth vertical scrolling of Reception kiosk panes via mouse wheel (2D & SBS modes),
/// arrow keys (`ArrowUp`/`ArrowDown`), header `Scroll Up`/`Scroll Down` buttons (mouse, SBS
/// pointer, or VR laser), and VR controller thumbstick / joystick (`OpenXR` mode).
///
/// `PageUp` / `PageDown` are reserved cleanly for Reception wizard linear step navigation (`FEAT-56`).
pub fn handle_intake_lobby_scroll(
    mut wheel_events: Option<MessageReader<MouseWheel>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    time: Option<Res<Time>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    stereo_cursor: Option<Res<StereoUiCursorState>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    scroll_buttons: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    mut panes: Query<(
        &IntakeScrollPane,
        &ComputedNode,
        &UiGlobalTransform,
        &mut ScrollPosition,
    )>,
) {
    const JOYSTICK_DEADZONE: f32 = 0.20;
    const JOYSTICK_SCROLL_SPEED: f32 = 300.0;

    let mut wheel_delta_y = 0.0_f32;
    if let Some(reader) = wheel_events.as_mut() {
        for ev in reader.read() {
            wheel_delta_y += match ev.unit {
                MouseScrollUnit::Line => -ev.y * 36.0,
                MouseScrollUnit::Pixel => -ev.y,
            };
        }
    }

    let mut settings_delta_y = 0.0_f32;
    if let Some(k) = keys.as_deref() {
        let alt_held = k.pressed(KeyCode::AltLeft) || k.pressed(KeyCode::AltRight);
        if !alt_held {
            if k.just_pressed(KeyCode::ArrowDown) {
                settings_delta_y += 48.0;
            }
            if k.just_pressed(KeyCode::ArrowUp) {
                settings_delta_y -= 48.0;
            }
        }
    }

    // VR controller thumbstick / joystick scrolling (OpenXR mode).
    let mut joystick_delta_y = 0.0_f32;
    if let Some(snap) = snapshot.as_deref() {
        let dt = time
            .as_deref()
            .map(|t| t.delta_secs())
            .unwrap_or(1.0 / 90.0)
            .clamp(0.0, 0.25);
        let left_y = snap.left.joystick.y.abs();
        let right_y = snap.right.joystick.y.abs();
        let joy_y = if left_y >= right_y {
            snap.left.joystick.y
        } else {
            snap.right.joystick.y
        };
        if joy_y.abs() > JOYSTICK_DEADZONE {
            joystick_delta_y = -joy_y * JOYSTICK_SCROLL_SPEED * dt;
        }
    }

    for (interaction, action) in &scroll_buttons {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::ScrollSettingsUp => settings_delta_y -= 140.0,
            IntakeButtonAction::ScrollSettingsDown => settings_delta_y += 140.0,
            _ => {}
        }
    }

    let total_input_delta = wheel_delta_y + joystick_delta_y;
    if total_input_delta.abs() < 1e-4 && settings_delta_y.abs() < 1e-4 {
        return;
    }

    let cursor_pos = if let Some(sc) = stereo_cursor.as_deref()
        && sc.visible
    {
        Some(sc.ui_physical_pos)
    } else {
        windows
            .single()
            .ok()
            .and_then(|w| w.physical_cursor_position())
    };

    let hovered_pane = cursor_pos.and_then(|pos| {
        panes
            .iter()
            .find(|(_, computed, tf, _)| computed.contains_point(**tf, pos))
            .map(|(pane, _, _, _)| *pane)
    });
    let wheel_target = hovered_pane.unwrap_or(IntakeScrollPane::Settings);

    for (pane, computed, _, mut scroll) in &mut panes {
        let mut delta = 0.0_f32;
        if *pane == wheel_target {
            delta += total_input_delta;
        }
        if *pane == IntakeScrollPane::Settings {
            delta += settings_delta_y;
        }
        if delta.abs() < 1e-4 {
            continue;
        }

        let next_y = scroll.y + delta;
        if computed.size().y > 0.0 && computed.content_size().y > 0.0 {
            let max_scroll = ((computed.content_size().y - computed.size().y).max(0.0))
                * computed.inverse_scale_factor();
            scroll.y = next_y.clamp(0.0, max_scroll);
        } else {
            scroll.y = next_y.max(0.0);
        }
    }
}

pub fn exit_intake_lobby(
    mut commands: Commands,
    entities: Query<Entity, With<IntakeLobbyEntity>>,
    mut armrest_cal: Option<ResMut<ArmrestCalibrationState>>,
    mut clipboard_state: Option<ResMut<crate::reception::ReceptionClipboardState>>,
) {
    if let Some(cal) = armrest_cal.as_deref_mut() {
        cal.cancel_capture();
    }
    if let Some(cs) = clipboard_state.as_deref_mut() {
        cs.clear_grab_for_exit();
    }
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
    info!(target: "comply::visuals", "Despawned IntakeLobby studio and UI");
}

fn capture_armrests_from_snapshot(
    snap: &XrInputSnapshot,
    comfort: &mut ComfortConfig,
) -> Option<(ArmrestLayout, &'static str)> {
    let left = snap
        .left
        .tracked
        .then(|| snap.left.wrist_socket_world_pos());
    let right = snap
        .right
        .tracked
        .then(|| snap.right.wrist_socket_world_pos());
    let mode_label = match (left.is_some(), right.is_some()) {
        (true, true) => "both hands",
        (true, false) | (false, true) => "mirrored hand",
        (false, false) => return None,
    };
    let layout = ArmrestLayout::from_wrist_sockets(left, right)?;
    comfort.armrest_half_width_m = layout.half_width_m;
    comfort.armrest_height_m = layout.top_y;
    comfort.armrest_forward_z_m = layout.anchor_z;
    Some((layout, mode_label))
}

fn format_armrest_summary_cm(layout: ArmrestLayout) -> String {
    format!(
        "W ±{}cm | H {}cm | D {}cm",
        (layout.half_width_m * 100.0).round() as i32,
        (layout.top_y * 100.0).round() as i32,
        (layout.anchor_z * 100.0).round() as i32,
    )
}

/// Handles Intake Lobby real-life chair armrest calibration (`FEAT-41`, `FEAT-55`).
#[allow(clippy::too_many_arguments)]
pub fn handle_intake_armrest_alignment(
    time: Option<Res<Time>>,
    wizard: Option<Res<crate::reception::ReceptionWizardState>>,
    changed_interactions: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    mut comfort: ResMut<ComfortConfig>,
    mut armrest_cal: ResMut<ArmrestCalibrationState>,
    mut consent: ResMut<IntakeConsentState>,
    mut sfx_events: Option<MessageWriter<ChamberSfxEvent>>,
    mut previews: Query<(&ArmrestGhostPreview, &mut Transform, &mut Visibility)>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut labels: Query<(&IntakeLabel, &mut Text)>,
) {
    let dt = time
        .as_deref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.25);
    let elapsed = time.as_deref().map(|t| t.elapsed_secs()).unwrap_or(0.0);

    // Contextual Step 4 preview illumination (`FEAT-55`): automatically show 3D armrest ghosts
    // when entering `ReceptionStep::ChairFit` and hide them upon leaving the step.
    if let Some(wiz) = wizard.as_deref() {
        let on_fit_step = wiz.current_step == crate::reception::ReceptionStep::ChairFit;
        if on_fit_step && !armrest_cal.auto_preview_step_active {
            armrest_cal.auto_preview_step_active = true;
            armrest_cal.show_preview = true;
        } else if !on_fit_step && armrest_cal.auto_preview_step_active {
            armrest_cal.auto_preview_step_active = false;
            armrest_cal.show_preview = false;
        }
    }

    if armrest_cal.confirm_flash_secs > 0.0 {
        armrest_cal.confirm_flash_secs = (armrest_cal.confirm_flash_secs - dt).max(0.0);
    }

    for (interaction, action) in &changed_interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::AlignArmrestsToHands => {
                if armrest_cal.countdown_secs.is_some() {
                    armrest_cal.countdown_secs = None;
                    consent.status_message = Some("Armrest hand-capture cancelled.".to_string());
                } else {
                    armrest_cal.countdown_secs = Some(ARMREST_CAPTURE_COUNTDOWN_SECS);
                    armrest_cal.show_preview = true;
                    consent.status_message = Some(
                        "Rest both hands on your real chair armrests... capturing in 2.5s."
                            .to_string(),
                    );
                }
            }
            IntakeButtonAction::ToggleArmrestPreview => {
                armrest_cal.show_preview = !armrest_cal.show_preview;
                consent.status_message = Some(if armrest_cal.show_preview {
                    "3D armrest alignment preview: On.".to_string()
                } else {
                    "3D armrest alignment preview: Off.".to_string()
                });
            }
            IntakeButtonAction::ArmrestWidthDown => {
                comfort.step_armrest_half_width(-ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ArmrestWidthUp => {
                comfort.step_armrest_half_width(ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ArmrestHeightDown => {
                comfort.step_armrest_height(-ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ArmrestHeightUp => {
                comfort.step_armrest_height(ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ArmrestDepthDown => {
                comfort.step_armrest_forward_z(-ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ArmrestDepthUp => {
                comfort.step_armrest_forward_z(ARMREST_MANUAL_STEP_M);
                armrest_cal.show_preview = true;
            }
            IntakeButtonAction::ResetArmrests => {
                comfort.reset_armrests();
                armrest_cal.countdown_secs = None;
                consent.status_message =
                    Some("Armrest alignment reset to chair defaults.".to_string());
            }
            _ => {}
        }
    }

    let mut trigger_capture: Option<&'static str> = None;
    if let Some(remaining) = armrest_cal.countdown_secs.as_mut() {
        *remaining -= dt;
        if *remaining <= 0.0 {
            armrest_cal.countdown_secs = None;
            trigger_capture = Some("countdown");
        }
    }

    if let Some(snap) = snapshot.as_deref() {
        let dual_grip_held = snap.left.tracked
            && snap.right.tracked
            && snap.left.grip_pressed
            && snap.right.grip_pressed
            && !snap.is_safeword_chord_held();
        if dual_grip_held {
            if !armrest_cal.dual_grip_latched {
                armrest_cal.dual_grip_hold_secs += dt;
                if armrest_cal.dual_grip_hold_secs >= ARMREST_DUAL_GRIP_HOLD_SECS {
                    armrest_cal.dual_grip_latched = true;
                    armrest_cal.dual_grip_hold_secs = 0.0;
                    armrest_cal.countdown_secs = None;
                    armrest_cal.show_preview = true;
                    trigger_capture = Some("dual-grip");
                }
            }
        } else {
            armrest_cal.dual_grip_hold_secs = 0.0;
            armrest_cal.dual_grip_latched = false;
        }
    } else {
        armrest_cal.dual_grip_hold_secs = 0.0;
        armrest_cal.dual_grip_latched = false;
    }

    if let Some(source) = trigger_capture {
        if let Some(snap) = snapshot.as_deref()
            && let Some((layout, mode_label)) = capture_armrests_from_snapshot(snap, &mut comfort)
        {
            armrest_cal.confirm_flash_secs = 0.45;
            if let Some(writer) = sfx_events.as_mut() {
                writer.write(ChamberSfxEvent::new(ChamberSfxKind::ComplianceChime));
            }
            consent.status_message = Some(format!(
                "Armrests aligned ({mode_label}, {source}): {}.",
                format_armrest_summary_cm(layout)
            ));
            info!(
                target: "comply::visuals",
                source,
                mode = mode_label,
                half_width_m = layout.half_width_m,
                top_y = layout.top_y,
                anchor_z = layout.anchor_z,
                "Captured real-life chair armrest alignment"
            );
        } else {
            consent.status_message = Some(
                "No tracked VR controllers detected — use W± / H± / D± buttons to tune armrests."
                    .to_string(),
            );
        }
    }

    let layout = ArmrestLayout::from_comfort(&comfort);
    let preview_visible = armrest_cal.show_preview || armrest_cal.countdown_secs.is_some();
    let desired_vis = if preview_visible {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

    let (ghost_color, ghost_emissive) = if armrest_cal.confirm_flash_secs > 0.0 {
        (
            Color::srgba(0.28, 0.92, 0.64, 0.46),
            LinearRgba::new(0.08, 0.34, 0.22, 1.0),
        )
    } else if armrest_cal.countdown_secs.is_some() {
        let wave = 0.5 + 0.5 * (elapsed * std::f32::consts::TAU * 0.55).sin();
        (
            Color::srgba(0.32, 0.84, 0.82, 0.32 + 0.14 * wave),
            LinearRgba::new(0.10, 0.28 + 0.08 * wave, 0.30, 1.0),
        )
    } else {
        (
            Color::srgba(0.24, 0.78, 0.90, 0.30),
            LinearRgba::new(0.06, 0.22, 0.28, 1.0),
        )
    };

    for (preview, mut tf, mut vis) in &mut previews {
        let sx = match preview.side {
            HandSide::Left => -1.0_f32,
            HandSide::Right => 1.0_f32,
        };
        let target = Vec3::new(sx * layout.half_width_m, layout.top_y, layout.anchor_z);
        if (tf.translation - target).length_squared() > 1e-7 {
            tf.translation = target;
        }
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if preview_visible
            && let Some(mats) = materials.as_deref_mut()
            && let Some(mut mat) = mats.get_mut(&preview.material)
        {
            mat.base_color = ghost_color;
            mat.emissive = ghost_emissive;
        }
    }

    for (tag, mut text) in &mut labels {
        let updated = match *tag {
            IntakeLabel::ArmrestAlignButton => {
                if let Some(rem) = armrest_cal.countdown_secs {
                    format!("Rest Hands on Armrests... {:.1}s", rem.max(0.0))
                } else {
                    "Align Armrests to Hands (2.5s)".to_string()
                }
            }
            IntakeLabel::ArmrestPreviewToggle => {
                if armrest_cal.show_preview {
                    "Preview: On".to_string()
                } else {
                    "Preview: Off".to_string()
                }
            }
            IntakeLabel::ArmrestSummaryValue => {
                if armrest_cal.dual_grip_hold_secs > 0.05 && !armrest_cal.dual_grip_latched {
                    let pct = ((armrest_cal.dual_grip_hold_secs / ARMREST_DUAL_GRIP_HOLD_SECS)
                        * 100.0)
                        .clamp(0.0, 100.0)
                        .round() as u32;
                    format!(
                        "Armrests: {} (Dual-Grip Capture: {pct}%)",
                        format_armrest_summary_cm(layout)
                    )
                } else {
                    format!(
                        "Armrests: {} (Hold Both Grips 0.6s in VR)",
                        format_armrest_summary_cm(layout)
                    )
                }
            }
            _ => continue,
        };
        if text.0 != updated {
            text.0 = updated;
        }
    }
}

/// Handles collapsible Addendum A / section headers (`FEAT-42`) and refreshes the masthead
/// designation badge, section summary badges, and readiness checklist (`<= 15` Bevy parameters).
#[allow(clippy::too_many_arguments)]
pub fn handle_intake_form_sections_and_readiness(
    changed_interactions: Query<(&Interaction, &IntakeButtonAction), Changed<Interaction>>,
    mut sections: ResMut<IntakeFormSectionState>,
    mut collapsible_bodies: Query<(&IntakeCollapsibleBody, &mut Node, Option<&mut Visibility>)>,
    browser: Res<LocalFileBrowserState>,
    safety: Res<SafetyConfig>,
    comfort: Res<ComfortConfig>,
    consent: Res<IntakeConsentState>,
    session_defaults: Res<SessionDefaults>,
    mantra_bank: Option<Res<UserMantraBank>>,
    ambience: Option<Res<ChamberAmbienceConfig>>,
    intiface: Option<Res<IntifaceConfig>>,
    designation: Option<Res<SessionDesignationConfig>>,
    photic_cfg: Option<Res<EntrainmentHeadsetConfig>>,
    photic_unlock: Option<Res<EntrainmentUnlockState>>,
    mut labels: Query<(&IntakeLabel, &mut Text, Option<&mut TextColor>)>,
) {
    for (interaction, action) in &changed_interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            IntakeButtonAction::ToggleSectionConditioningModules => {
                sections.toggle(IntakeFormSection::ConditioningModules);
            }
            IntakeButtonAction::ToggleSectionAudioHardware => {
                sections.toggle(IntakeFormSection::AudioAndHardware);
            }
            IntakeButtonAction::ToggleSectionPhoticAddendum => {
                sections.toggle(IntakeFormSection::PhoticAddendum);
            }
            _ => {}
        }
    }

    for (body, mut node, vis_opt) in &mut collapsible_bodies {
        let open = sections.is_open(body.0);
        let desired = if open { Display::Flex } else { Display::None };
        if node.display != desired {
            node.display = desired;
        }
        if let Some(mut vis) = vis_opt {
            let desired_vis = if open {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if *vis != desired_vis {
                *vis = desired_vis;
            }
        }
    }

    let desig_label = designation
        .as_deref()
        .map(|d| d.ui_label())
        .unwrap_or_else(|| "Auto (Chamber)".to_string());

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

    let hum_on = ambience.as_deref().is_some_and(|a| a.hum_enabled);
    let elastic_on = comfort.enable_elastic_restraint_haptics;
    let intiface_on = intiface.as_deref().is_some_and(|i| i.enabled);
    let photic_unlocked = photic_unlock
        .as_deref()
        .is_some_and(|u| u.unlocked_for_session);
    let photic_armed = photic_unlocked && photic_cfg.as_deref().is_some_and(|c| c.enabled);

    let media_ready = browser.selected_file.is_some();
    let pse_ready = safety.photosensitivity_tier != PhotosensitivityTier::ExpandedHypno
        || consent.expanded_hypno_acknowledged;
    let painful_ready = session_defaults.gaze_punishment != GazePunishmentMode::Painful
        || consent.painful_punishment_acknowledged;
    let safety_ready = pse_ready && painful_ready;

    for (tag, mut text, color_opt) in &mut labels {
        let (updated, desired_color) = match *tag {
            IntakeLabel::MastheadDesignationBadge => (
                format!("FORM CVR-02 // SUBJECT: {desig_label} // OFFLINE LOCAL SESSION"),
                None,
            ),
            IntakeLabel::SectionModulesHeader => {
                let arrow = if sections.conditioning_modules_open {
                    "[-]"
                } else {
                    "[+]"
                };
                let summary = if active_modules == 0 {
                    "All Off".to_string()
                } else {
                    format!("{active_modules} Active")
                };
                (
                    format!("{arrow} SECTION IV. OPT-IN CONDITIONING MODULES ({summary})"),
                    None,
                )
            }
            IntakeLabel::SectionHardwareHeader => {
                let arrow = if sections.audio_hardware_open {
                    "[-]"
                } else {
                    "[+]"
                };
                (
                    format!(
                        "{arrow} SECTION V. AUDIO, HAPTICS & DEVICES (Hum {} · Elastic {} · Intiface {})",
                        if hum_on { "On" } else { "Off" },
                        if elastic_on { "On" } else { "Off" },
                        if intiface_on { "On" } else { "Off" }
                    ),
                    None,
                )
            }
            IntakeLabel::SectionPhoticHeader => {
                let arrow = if sections.photic_addendum_open {
                    "[-]"
                } else {
                    "[+]"
                };
                let badge = if photic_armed {
                    "ARMED"
                } else if photic_unlocked {
                    "Unlocked (Off)"
                } else {
                    "Locked"
                };
                (
                    format!(
                        "{arrow} ADDENDUM A. FLASHING ENTRAINMENT HEADSET (PSE WAIVER — {badge})"
                    ),
                    None,
                )
            }
            IntakeLabel::ChecklistMediaStatus => {
                if media_ready {
                    ("[X] Media Attached".to_string(), Some(KIOSK_INK_OK))
                } else {
                    (
                        "[X] Open-Ended Mode (No Media — Exit via Safeword)".to_string(),
                        Some(KIOSK_INK_OK),
                    )
                }
            }
            IntakeLabel::ChecklistSafetyStatus => {
                if safety_ready {
                    ("[X] Safety Tier Confirmed".to_string(), Some(KIOSK_INK_OK))
                } else if !pse_ready {
                    (
                        "[ ] Acknowledge Tier 3 PSE Notice".to_string(),
                        Some(KIOSK_INK_WARN),
                    )
                } else {
                    (
                        "[ ] Confirm Painful Aversion Notice".to_string(),
                        Some(KIOSK_INK_WARN),
                    )
                }
            }
            _ => continue,
        };
        if text.0 != updated {
            text.0 = updated;
        }
        if let (Some(col), Some(mut tc)) = (desired_color, color_opt)
            && tc.0 != col
        {
            tc.0 = col;
        }
    }
}
