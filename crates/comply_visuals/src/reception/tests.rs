use std::fs;
use std::time::Duration;

use bevy::app::App;
use bevy::asset::Assets;
use bevy::camera::visibility::Visibility;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::Messages;
use bevy::ecs::query::With;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseButton, MouseScrollUnit, MouseWheel};
use bevy::math::{Vec2, Vec3};
use bevy::mesh::Mesh;
use bevy::pbr::StandardMaterial;
use bevy::state::app::StatesPlugin;
use bevy::state::state::{OnEnter, OnExit, State};
use bevy::time::{TimePlugin, TimeUpdateStrategy};
use bevy::transform::components::Transform;
use bevy::ui::widget::{Button, Text};
use bevy::ui::{ComputedNode, Display, Interaction, Node, ScrollPosition, UiGlobalTransform};
use comply_director::{BUILTIN_ENVIRONMENTS, ComplyDirectorPlugin, SessionMediaMode, SessionState};
use comply_dsp::{ChamberAmbienceConfig, ChamberSfxEvent, ChamberSfxKind, MicBreathSyncConfig};
use comply_media::{LoadMediaCommand, MediaSessionHandle, MediaTransportCommand};
use comply_safety::{
    ComfortConfig, ComplySafetyPlugin, EntrainmentHeadsetConfig, EntrainmentUnlockState,
    GazePunishmentMode, IntifaceConfig, IntifaceControlEvent, PhotosensitivityTier, ProfilePath,
    SafetyConfig, SessionDefaults, StereoDesktopMode,
};
use comply_xr::{ComplyXrPlugin, HandSide, PostureCalibration, XrInputSnapshot};
use tempfile::tempdir;

use crate::conditioning_stage::{
    enter_conditioning_visualizer_view, exit_conditioning_visualizer_view,
};
use crate::file_browser::{BrowserEntryKind, LocalFileBrowserState, NativeFilePickerState};
use crate::reception::cli_export::CliClipboardSink;
use crate::reception::handlers::{
    handle_reception_wizard_navigation, sync_reception_dossier_labels, sync_reception_wizard_ui,
};
use crate::reception::layout::{KIOSK_ACCENT_STAMP, KIOSK_FIELD_BG};
use crate::reception::lobby::{
    enter_intake_lobby, exit_intake_lobby, handle_intake_armrest_alignment,
    handle_intake_copy_cli_arguments, handle_intake_form_sections_and_readiness,
    handle_intake_lobby_interactions, handle_intake_lobby_scroll, handle_intake_mic_breath_toggle,
    handle_intake_photic_controls, poll_native_file_picker, refresh_intake_intiface_labels,
    refresh_intake_lobby_labels, refresh_intake_photic_labels,
};
use crate::reception::room::{
    RECEPTION_KIOSK_CENTER, ReceptionLoungeState, animate_reception_lounge,
};
use crate::reception::state::{
    ModulesTab, ReceptionLocalMediaPanel, ReceptionModulesTabPane, ReceptionPainfulConsentGate,
    ReceptionStep, ReceptionStepBody, ReceptionTier3ConsentGate, ReceptionVideoFormatBlock,
    ReceptionWizardState,
};
use crate::reception::types::{
    ArmrestCalibrationState, ArmrestGhostPreview, IntakeButtonAction, IntakeCollapsibleBody,
    IntakeConsentState, IntakeFormSectionState, IntakeLabel, IntakeLobbyEntity, IntakeScrollPane,
    compute_button_interaction_color,
};
use crate::stereo_compositor::remap_window_cursor_to_stereo_ui;
use crate::video::YuvVideoMaterial;
use crate::video_projection::VideoProjectionConfig;
use crate::visualizer::{
    CrtOscilloscopeMaterial, HypnoVisualizerMaterial, VisualizerConfig, VisualizerMode,
};
use crate::vr_world_ui::{
    VR_UI_PANEL_HEIGHT_M, VR_UI_PANEL_WIDTH_M, VR_UI_TEX_HEIGHT, VR_UI_TEX_WIDTH,
    intersect_ray_with_ui_panel,
};

fn click_button(app: &mut App, target: IntakeButtonAction) {
    let entity = app
        .world_mut()
        .query::<(Entity, &IntakeButtonAction)>()
        .iter(app.world())
        .find_map(|(e, a)| (*a == target).then_some(e))
        .unwrap_or_else(|| panic!("button {target:?} not found in Reception/IntakeLobby"));

    *app.world_mut()
        .entity_mut(entity)
        .get_mut::<Interaction>()
        .expect("Button must have Interaction") = Interaction::Pressed;
    app.update();
    if let Ok(mut e) = app.world_mut().get_entity_mut(entity)
        && let Some(mut interaction) = e.get_mut::<Interaction>()
    {
        *interaction = Interaction::None;
    }
}

fn label_text(app: &mut App, target: IntakeLabel) -> String {
    app.world_mut()
        .query::<(&IntakeLabel, &Text)>()
        .iter(app.world())
        .find_map(|(tag, txt)| (*tag == target).then(|| txt.0.clone()))
        .unwrap_or_else(|| panic!("label {target:?} not found"))
}

fn build_reception_wizard_test_app(start_dir: std::path::PathBuf) -> App {
    let mut app = App::new();
    app.insert_resource(ProfilePath(None))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )))
        .insert_resource(LocalFileBrowserState::from_dir(start_dir))
        .init_resource::<NativeFilePickerState>()
        .init_resource::<IntakeConsentState>()
        .init_resource::<IntakeFormSectionState>()
        .init_resource::<ArmrestCalibrationState>()
        .init_resource::<ReceptionWizardState>()
        .init_resource::<ReceptionLoungeState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VisualizerConfig>()
        .init_resource::<ChamberAmbienceConfig>()
        .init_resource::<MicBreathSyncConfig>()
        .init_resource::<IntifaceConfig>()
        .init_resource::<comply_safety::IntifaceStatusSnapshot>()
        .init_resource::<EntrainmentHeadsetConfig>()
        .init_resource::<EntrainmentUnlockState>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .add_message::<IntifaceControlEvent>()
        .add_message::<ChamberSfxEvent>()
        .add_message::<LoadMediaCommand>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyXrPlugin {
                force_desktop: true,
            },
            comply_media::ComplyMediaPlugin::headless(),
            ComplyDirectorPlugin,
        ))
        .add_systems(OnEnter(SessionState::IntakeLobby), enter_intake_lobby)
        .add_systems(
            bevy::app::Update,
            (
                poll_native_file_picker,
                handle_intake_lobby_interactions,
                handle_reception_wizard_navigation,
                handle_intake_form_sections_and_readiness,
                handle_intake_armrest_alignment,
                handle_intake_mic_breath_toggle,
                handle_intake_photic_controls,
                handle_intake_copy_cli_arguments,
                sync_reception_wizard_ui,
                sync_reception_dossier_labels,
                refresh_intake_lobby_labels,
                refresh_intake_intiface_labels,
                refresh_intake_photic_labels,
                animate_reception_lounge,
            )
                .chain()
                .before(comply_safety::ComplySet::DirectorLogic)
                .run_if(bevy::state::condition::in_state(SessionState::IntakeLobby)),
        )
        .add_systems(OnExit(SessionState::IntakeLobby), exit_intake_lobby);

    app.update();
    app.update();
    app
}

#[test]
fn strict_linear_step_progression_prevents_skipping_ahead_and_allows_back_review() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Welcome
    );

    // Attempting to jump directly to SignOff or Chamber must be refused.
    click_button(&mut app, IntakeButtonAction::WizardJumpStep(5));
    click_button(&mut app, IntakeButtonAction::WizardJumpStep(2));
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Welcome
    );

    // Step linearly Welcome -> Media -> Chamber -> ChairFit -> ModulesAndGear -> SignOff.
    for expected in [
        ReceptionStep::Media,
        ReceptionStep::Chamber,
        ReceptionStep::ChairFit,
        ReceptionStep::ModulesAndGear,
        ReceptionStep::SignOff,
    ] {
        click_button(&mut app, IntakeButtonAction::WizardNext);
        assert_eq!(
            app.world().resource::<ReceptionWizardState>().current_step,
            expected
        );
    }

    // Only SignOff step body is Flex + Inherited; all others are None + Hidden.
    {
        let mut q = app
            .world_mut()
            .query::<(&ReceptionStepBody, &Node, &Visibility)>();
        for (body, node, vis) in q.iter(app.world()) {
            if body.0 == ReceptionStep::SignOff {
                assert_eq!(node.display, Display::Flex);
                assert_eq!(*vis, Visibility::Inherited);
            } else {
                assert_eq!(node.display, Display::None);
                assert_eq!(*vis, Visibility::Hidden);
            }
        }
    }

    // Back button steps back cleanly and allows jumping back to previously visited steps.
    click_button(&mut app, IntakeButtonAction::WizardBack);
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::ModulesAndGear
    );
    click_button(&mut app, IntakeButtonAction::WizardJumpStep(1));
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Media
    );
}

#[test]
fn step_media_hides_video_format_for_open_ended_and_audio_and_shows_for_video() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("01_audio.mp3"), b"audio").unwrap();
    fs::write(dir.path().join("02_video_180_sbs.mp4"), b"video").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> Media

    // Open-Ended by default -> local drawer & video format block hidden.
    {
        let mut local_q = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionLocalMediaPanel>>();
        assert_eq!(local_q.single(app.world()).unwrap().display, Display::None);
        let mut vid_q = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionVideoFormatBlock>>();
        assert_eq!(vid_q.single(app.world()).unwrap().display, Display::None);
    }

    // Switch to LocalFile card -> local media drawer shows, video format still hidden.
    click_button(&mut app, IntakeButtonAction::WizardSelectLocalMedia);
    app.update();
    {
        let mut local_q = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionLocalMediaPanel>>();
        assert_eq!(local_q.single(app.world()).unwrap().display, Display::Flex);
        let mut vid_q = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionVideoFormatBlock>>();
        assert_eq!(vid_q.single(app.world()).unwrap().display, Display::None);
    }

    // Select MP3 (row 0) -> video format remains hidden!
    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    app.update();
    {
        let mut vid_q = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionVideoFormatBlock>>();
        assert_eq!(vid_q.single(app.world()).unwrap().display, Display::None);
    }

    // Select MP4 (row 1) -> video format reveals!
    click_button(&mut app, IntakeButtonAction::BrowserRow(1));
    app.update();
    {
        let mut vid_q = app
            .world_mut()
            .query_filtered::<(&Node, &Visibility), With<ReceptionVideoFormatBlock>>();
        let (node, vis) = vid_q.single(app.world()).unwrap();
        assert_eq!(node.display, Display::Flex);
        assert_eq!(*vis, Visibility::Inherited);
    }
}

#[test]
fn step_chamber_eight_cards_select_every_environment_and_update_transom() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    click_button(&mut app, IntakeButtonAction::WizardNext);
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> Chamber

    for (idx, env) in BUILTIN_ENVIRONMENTS.iter().enumerate() {
        click_button(&mut app, IntakeButtonAction::SelectEnvironment(idx));
        assert_eq!(
            app.world().resource::<SessionDefaults>().environment,
            env.id
        );
    }
}

#[test]
fn step_fit_automatically_shows_and_hides_3d_armrest_ghost_previews() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    let preview_vis = |app: &mut App| -> Vec<Visibility> {
        app.world_mut()
            .query_filtered::<&Visibility, With<ArmrestGhostPreview>>()
            .iter(app.world())
            .copied()
            .collect()
    };

    assert_eq!(preview_vis(&mut app), vec![Visibility::Hidden; 2]);
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> Media
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> Chamber
    app.update();
    assert_eq!(preview_vis(&mut app), vec![Visibility::Hidden; 2]);

    click_button(&mut app, IntakeButtonAction::WizardNext); // -> ChairFit
    app.update();
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::ChairFit
    );
    assert_eq!(preview_vis(&mut app), vec![Visibility::Visible; 2]);

    click_button(&mut app, IntakeButtonAction::ArmrestWidthUp);
    click_button(&mut app, IntakeButtonAction::ToggleElasticRestraintHaptics);
    click_button(&mut app, IntakeButtonAction::CycleStereoDesktopMode);
    assert!((app.world().resource::<ComfortConfig>().armrest_half_width_m - 0.46).abs() < 1e-4);
    assert!(
        !app.world()
            .resource::<ComfortConfig>()
            .enable_elastic_restraint_haptics
    );
    assert_eq!(
        app.world().resource::<ComfortConfig>().stereo_desktop_mode,
        StereoDesktopMode::FullSbs
    );

    click_button(&mut app, IntakeButtonAction::WizardNext); // -> ModulesAndGear
    app.update();
    assert_eq!(preview_vis(&mut app), vec![Visibility::Hidden; 2]);

    click_button(&mut app, IntakeButtonAction::WizardBack); // -> ChairFit
    app.update();
    assert_eq!(preview_vis(&mut app), vec![Visibility::Visible; 2]);
    click_button(&mut app, IntakeButtonAction::WizardBack); // -> Chamber
    app.update();
    assert_eq!(preview_vis(&mut app), vec![Visibility::Hidden; 2]);
}

#[test]
fn step_modules_tabs_toggle_protocols_audio_intiface_and_photic_hold_unlock() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    for _ in 0..4 {
        click_button(&mut app, IntakeButtonAction::WizardNext); // -> ModulesAndGear
    }
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::ModulesAndGear
    );

    let pane_state = |app: &mut App, target: ModulesTab| -> (Display, Visibility) {
        app.world_mut()
            .query::<(&ReceptionModulesTabPane, &Node, &Visibility)>()
            .iter(app.world())
            .find_map(|(pane, node, vis)| (pane.0 == target).then_some((node.display, *vis)))
            .unwrap()
    };

    assert_eq!(
        pane_state(&mut app, ModulesTab::Protocols),
        (Display::Flex, Visibility::Inherited)
    );
    assert_eq!(
        pane_state(&mut app, ModulesTab::AudioAndDevices),
        (Display::None, Visibility::Hidden)
    );

    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::TogglePauseMediaOnLookAway);
    app.update();
    assert_eq!(
        app.world().resource::<SessionDefaults>().gaze_punishment,
        GazePunishmentMode::Painful
    );
    assert!(label_text(&mut app, IntakeLabel::WizardModulesTabProtocols).contains("2 Active"));
    assert!(
        label_text(&mut app, IntakeLabel::StepModulesPainfulNote)
            .contains("PAINFUL HARSH AVERSION")
    );

    click_button(&mut app, IntakeButtonAction::WizardSelectModulesTab(1));
    app.update();
    assert_eq!(
        pane_state(&mut app, ModulesTab::Protocols),
        (Display::None, Visibility::Hidden)
    );
    assert_eq!(
        pane_state(&mut app, ModulesTab::AudioAndDevices),
        (Display::Flex, Visibility::Inherited)
    );

    click_button(&mut app, IntakeButtonAction::ToggleChamberHum);
    click_button(&mut app, IntakeButtonAction::CycleNoiseBed);
    click_button(&mut app, IntakeButtonAction::CycleBinauralBeat);
    click_button(&mut app, IntakeButtonAction::ToggleMicBreathSync);
    click_button(&mut app, IntakeButtonAction::ToggleIntiface);
    click_button(&mut app, IntakeButtonAction::IntifaceCapDown);
    assert!(!app.world().resource::<ChamberAmbienceConfig>().hum_enabled);
    assert!(app.world().resource::<MicBreathSyncConfig>().enabled);
    assert!(app.world().resource::<IntifaceConfig>().enabled);
    assert!((app.world().resource::<IntifaceConfig>().max_intensity_cap - 0.70).abs() < 1e-4);

    click_button(&mut app, IntakeButtonAction::ToggleSectionPhoticAddendum);
    click_button(&mut app, IntakeButtonAction::TogglePhoticWaiverAck);
    let hold_ent = app
        .world_mut()
        .query::<(Entity, &IntakeButtonAction)>()
        .iter(app.world())
        .find_map(|(e, a)| (*a == IntakeButtonAction::HoldPhoticUnlock).then_some(e))
        .unwrap();
    *app.world_mut()
        .entity_mut(hold_ent)
        .get_mut::<Interaction>()
        .unwrap() = Interaction::Pressed;
    for _ in 0..16 {
        app.update();
    }
    *app.world_mut()
        .entity_mut(hold_ent)
        .get_mut::<Interaction>()
        .unwrap() = Interaction::None;
    assert!(
        app.world()
            .resource::<EntrainmentUnlockState>()
            .unlocked_for_session
    );
    click_button(&mut app, IntakeButtonAction::TogglePhoticEnabled);
    assert!(app.world().resource::<EntrainmentHeadsetConfig>().enabled);
    assert!(
        app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision
    );
    click_button(&mut app, IntakeButtonAction::TogglePhoticPeripheralBlock);
    assert!(
        !app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision
    );
    click_button(&mut app, IntakeButtonAction::TogglePhoticPeripheralBlock);
    assert!(
        app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .block_peripheral_vision
    );
    assert_eq!(
        app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .visor_style,
        comply_safety::EntrainmentVisorStyle::ClinicalVisor
    );
    click_button(&mut app, IntakeButtonAction::CyclePhoticVisorStyle);
    assert_eq!(
        app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .visor_style,
        comply_safety::EntrainmentVisorStyle::GasMaskRespirator
    );
    click_button(&mut app, IntakeButtonAction::CyclePhoticVisorStyle);
    assert_eq!(
        app.world()
            .resource::<EntrainmentHeadsetConfig>()
            .visor_style,
        comply_safety::EntrainmentVisorStyle::ClinicalVisor
    );
}

#[test]
fn step_consent_dossier_gates_tier3_and_painful_then_launches_open_ended_and_media() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("session_track.mp3"), b"audio").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    for _ in 0..4 {
        click_button(&mut app, IntakeButtonAction::WizardNext);
    }
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> SignOff
    app.update();

    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::SignOff
    );

    let gate_vis = |app: &mut App| -> (Display, Display) {
        let t3 = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionTier3ConsentGate>>()
            .single(app.world())
            .unwrap()
            .display;
        let pf = app
            .world_mut()
            .query_filtered::<&Node, With<ReceptionPainfulConsentGate>>()
            .single(app.world())
            .unwrap()
            .display;
        (t3, pf)
    };

    assert_eq!(gate_vis(&mut app), (Display::None, Display::Flex));
    assert!(label_text(&mut app, IntakeLabel::DossierMediaSummary).contains("Open-Ended Mode"));
    assert!(label_text(&mut app, IntakeLabel::DossierProtocolsSummary).contains("Gaze PAINFUL"));

    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    app.update();
    assert_eq!(
        app.world().resource::<SafetyConfig>().photosensitivity_tier,
        PhotosensitivityTier::ExpandedHypno
    );
    assert_eq!(gate_vis(&mut app), (Display::Flex, Display::Flex));

    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    click_button(&mut app, IntakeButtonAction::ToggleExpandedHypnoAck);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    click_button(&mut app, IntakeButtonAction::TogglePainfulPunishmentAck);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
    assert_eq!(
        *app.world().resource::<SessionMediaMode>(),
        SessionMediaMode::OpenEndedNoMedia
    );

    app.world_mut()
        .write_message(comply_director::RequestSessionTransition::to(
            SessionState::EmergencySafeRoom,
        ));
    app.update();
    app.update();
    app.world_mut()
        .write_message(comply_director::RequestSessionTransition::to(
            SessionState::IntakeLobby,
        ));
    app.update();
    app.update();
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> Media
    click_button(&mut app, IntakeButtonAction::WizardSelectLocalMedia);
    click_button(&mut app, IntakeButtonAction::BrowserRow(0)); // select session_track.mp3
    for _ in 0..4 {
        click_button(&mut app, IntakeButtonAction::WizardNext); // -> SignOff
    }
    app.update();
    assert!(label_text(&mut app, IntakeLabel::DossierMediaSummary).contains("session_track.mp3"));
    assert!(
        !app.world()
            .resource::<IntakeConsentState>()
            .painful_punishment_acknowledged
    );
    click_button(&mut app, IntakeButtonAction::TogglePainfulPunishmentAck);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
    assert_eq!(
        *app.world().resource::<SessionMediaMode>(),
        SessionMediaMode::AttachedMedia
    );
}

#[test]
fn keyboard_step_shortcuts_emit_reception_chimes_without_conflicting_with_safeword_or_hotkeys() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    let tap_keys = |app: &mut App, held: &[KeyCode], pressed: KeyCode| -> Vec<ChamberSfxKind> {
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            for &k in held {
                keys.press(k);
            }
            keys.press(pressed);
        }
        app.update();
        let kinds = app
            .world()
            .resource::<Messages<ChamberSfxEvent>>()
            .iter_current_update_messages()
            .map(|e| e.kind)
            .collect();
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(pressed);
            for &k in held {
                keys.release(k);
            }
            keys.clear();
        }
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        kinds
    };

    // PageDown advances linearly Welcome -> Media with ReceptionStepChime.
    let sfx = tap_keys(&mut app, &[], KeyCode::PageDown);
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Media
    );
    assert!(sfx.contains(&ChamberSfxKind::ReceptionStepChime));

    // Alt+ArrowRight advances Media -> Chamber with ReceptionStepChime.
    let sfx = tap_keys(&mut app, &[KeyCode::AltLeft], KeyCode::ArrowRight);
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Chamber
    );
    assert!(sfx.contains(&ChamberSfxKind::ReceptionStepChime));

    // PageUp steps back Chamber -> Media with ReceptionStepChime.
    let sfx = tap_keys(&mut app, &[], KeyCode::PageUp);
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Media
    );
    assert!(sfx.contains(&ChamberSfxKind::ReceptionStepChime));

    // Alt+ArrowLeft steps back Media -> Welcome with ReceptionStepChime.
    let sfx = tap_keys(&mut app, &[KeyCode::AltLeft], KeyCode::ArrowLeft);
    assert_eq!(
        app.world().resource::<ReceptionWizardState>().current_step,
        ReceptionStep::Welcome
    );
    assert!(sfx.contains(&ChamberSfxKind::ReceptionStepChime));

    // Protected hotkeys ([Shift+PageDown], [KeyC], [F9], [Escape]) must never change wizard step.
    for (held, key) in [
        (&[KeyCode::ShiftLeft][..], KeyCode::PageDown),
        (&[][..], KeyCode::KeyC),
        (&[][..], KeyCode::F9),
        (&[][..], KeyCode::Escape),
    ] {
        let sfx = tap_keys(&mut app, held, key);
        assert_eq!(
            app.world().resource::<ReceptionWizardState>().current_step,
            ReceptionStep::Welcome,
            "Protected hotkey ({held:?}, {key:?}) must never alter wizard step"
        );
        assert!(!sfx.contains(&ChamberSfxKind::ReceptionStepChime));
    }

    // Advancing to SignOff and signing in emits ReceptionDoorUnlock!
    for _ in 0..5 {
        click_button(&mut app, IntakeButtonAction::WizardNext);
    }
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    let door_sfx: Vec<_> = app
        .world()
        .resource::<Messages<ChamberSfxEvent>>()
        .iter_current_update_messages()
        .map(|e| e.kind)
        .collect();
    assert!(door_sfx.contains(&ChamberSfxKind::ReceptionDoorUnlock));
}

#[test]
fn vr_laser_and_sbs_stereo_cursor_click_every_reception_wizard_step_cleanly() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    // 1. VR laser pointer ray from subject eyes hits centered Reception Kiosk near UV (0.5, 0.5).
    let panel_tf = Transform::from_translation(RECEPTION_KIOSK_CENTER);
    let (_world_hit, uv, _dist) = intersect_ray_with_ui_panel(
        Vec3::new(0.0, 1.08, -0.30),
        (RECEPTION_KIOSK_CENTER - Vec3::new(0.0, 1.08, -0.30)).normalize(),
        panel_tf,
        VR_UI_PANEL_WIDTH_M,
        VR_UI_PANEL_HEIGHT_M,
    )
    .expect("VR controller laser ray must hit centered Reception Kiosk");
    assert!((uv.x - 0.5).abs() < 0.05 && (uv.y - 0.5).abs() < 0.05);

    // 2. SBS stereo cursor remapping maps both Half-SBS eye halves cleanly into Kiosk UI pixel bounds.
    let (sbs_uv, left_ui) = remap_window_cursor_to_stereo_ui(
        StereoDesktopMode::HalfSbs,
        Vec2::new(480.0, 540.0),
        Vec2::new(1920.0, 1080.0),
        Vec2::new(VR_UI_TEX_WIDTH as f32, VR_UI_TEX_HEIGHT as f32),
    );
    assert!((sbs_uv.x - 0.5).abs() < 1e-4 && (sbs_uv.y - 0.5).abs() < 1e-4);
    assert!(left_ui.x <= VR_UI_TEX_WIDTH as f32 && left_ui.y <= VR_UI_TEX_HEIGHT as f32);

    // 3. Helper asserting an entity lies strictly under an active (Visible) ReceptionStepBody.
    let assert_control_under_step =
        |app: &mut App, action: IntakeButtonAction, expected_step: ReceptionStep| {
            let btn_entity = app
                .world_mut()
                .query::<(Entity, &IntakeButtonAction)>()
                .iter(app.world())
                .find_map(|(e, a)| (*a == action).then_some(e))
                .unwrap_or_else(|| panic!("Action {action:?} missing"));

            let mut cursor = btn_entity;
            let mut found_step = None;
            for _ in 0..8 {
                if let Some(step_body) = app
                    .world()
                    .entity(cursor)
                    .get::<ReceptionStepBody>()
                    .copied()
                {
                    found_step = Some(step_body.0);
                    break;
                }
                if let Some(parent) = app.world().entity(cursor).get::<ChildOf>() {
                    cursor = parent.parent();
                } else {
                    break;
                }
            }
            assert_eq!(found_step, Some(expected_step));

            let mut vis_q = app.world_mut().query::<(&ReceptionStepBody, &Visibility)>();
            for (body, vis) in vis_q.iter(app.world()) {
                let expected_vis = if body.0 == expected_step {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                assert_eq!(*vis, expected_vis);
            }
        };

    // Walk every step and verify key interactive controls are active ONLY on their active step.
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::CycleSessionDesignation,
        ReceptionStep::Welcome,
    );
    click_button(&mut app, IntakeButtonAction::WizardNext);
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::WizardSelectLocalMedia,
        ReceptionStep::Media,
    );
    click_button(&mut app, IntakeButtonAction::WizardNext);
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::SelectEnvironment(0),
        ReceptionStep::Chamber,
    );
    click_button(&mut app, IntakeButtonAction::WizardNext);
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::ArmrestWidthUp,
        ReceptionStep::ChairFit,
    );
    click_button(&mut app, IntakeButtonAction::WizardNext);
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::CycleFocusLock,
        ReceptionStep::ModulesAndGear,
    );
    click_button(&mut app, IntakeButtonAction::WizardNext);
    assert_control_under_step(
        &mut app,
        IntakeButtonAction::ConfirmConsentAndStart,
        ReceptionStep::SignOff,
    );
}

#[test]
fn user_can_pick_mp3_calibrate_configure_and_start_session_purely_via_intake_ui() {
    let dir = tempdir().expect("tempdir");
    let mp3 = dir.path().join("trance_session.mp3");
    fs::write(&mp3, b"fake mp3 bytes").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    assert_eq!(
        app.world()
            .resource::<LocalFileBrowserState>()
            .selected_file
            .as_ref(),
        Some(&mp3)
    );

    click_button(&mut app, IntakeButtonAction::CalibratePosture);
    app.update();
    assert!(app.world().resource::<PostureCalibration>().calibrated);

    click_button(&mut app, IntakeButtonAction::CycleVisualizer);
    assert_eq!(
        app.world().resource::<VisualizerConfig>().mode,
        VisualizerMode::ClassicHypnoticSpiral
    );
    click_button(&mut app, IntakeButtonAction::CycleVisualizerPalette);
    assert_eq!(
        app.world().resource::<VisualizerConfig>().palette,
        crate::visualizer::VisualizerPalette::ClassicMonochrome
    );
    click_button(&mut app, IntakeButtonAction::ToggleVisualizerDirection);
    assert!(!app.world().resource::<VisualizerConfig>().spiral_inward);

    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    assert_eq!(
        app.world().resource::<SafetyConfig>().photosensitivity_tier,
        PhotosensitivityTier::ExpandedHypno
    );

    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby,
        "Tier 3 start must require explicit PSE warning acknowledgement"
    );

    click_button(&mut app, IntakeButtonAction::ToggleExpandedHypnoAck);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);

    let load_msgs: Vec<_> = app
        .world()
        .resource::<Messages<LoadMediaCommand>>()
        .iter_current_update_messages()
        .cloned()
        .collect();
    assert_eq!(load_msgs.len(), 1);
    assert_eq!(load_msgs[0].path, mp3);
    assert!(load_msgs[0].autoplay);

    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
}

#[test]
fn intake_lobby_auto_detects_vr180_sbs_and_supports_manual_override() {
    let dir = tempdir().expect("tempdir");
    let vr_video = dir.path().join("chamber_loop_180_SBS.mp4");
    fs::write(&vr_video, b"fake mp4 bytes").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    {
        let proj = app.world().resource::<VideoProjectionConfig>();
        assert!(proj.auto_detected);
        assert_eq!(
            proj.spec.projection,
            comply_media::VideoProjectionMode::Dome180
        );
        assert_eq!(
            proj.spec.stereo,
            comply_media::VideoStereoLayout::SideBySide
        );
    }

    click_button(&mut app, IntakeButtonAction::CycleVideoProjection);
    click_button(&mut app, IntakeButtonAction::CycleVideoStereo);
    {
        let proj = app.world().resource::<VideoProjectionConfig>();
        assert!(!proj.auto_detected);
        assert_eq!(
            proj.spec.projection,
            comply_media::VideoProjectionMode::Dome360
        );
        assert_eq!(proj.spec.stereo, comply_media::VideoStereoLayout::TopBottom);
    }

    click_button(&mut app, IntakeButtonAction::CycleNoiseBed);
    click_button(&mut app, IntakeButtonAction::CycleBinauralBeat);
    click_button(&mut app, IntakeButtonAction::SynthGainUp);
    {
        let amb = app.world().resource::<ChamberAmbienceConfig>();
        assert_eq!(amb.noise_mode, comply_dsp::NoiseBedMode::Pink);
        assert_eq!(
            amb.binaural_preset,
            comply_dsp::BinauralBeatPreset::Alpha10Hz
        );
        assert!((amb.synth_gain - 0.25).abs() < 1e-4);
    }
}

#[test]
fn sbs_mode_disables_native_os_file_picker_and_cycles_stereo_modes() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    assert_eq!(
        app.world().resource::<ComfortConfig>().stereo_desktop_mode,
        StereoDesktopMode::Off
    );
    click_button(&mut app, IntakeButtonAction::CycleStereoDesktopMode);
    assert_eq!(
        app.world().resource::<ComfortConfig>().stereo_desktop_mode,
        StereoDesktopMode::FullSbs
    );

    click_button(&mut app, IntakeButtonAction::OpenNativeFilePicker);
    let status = app
        .world()
        .resource::<IntakeConsentState>()
        .status_message
        .clone()
        .unwrap_or_default();
    assert!(
        status.contains("SBS 3D mode") && status.contains("built-in"),
        "Expected helpful SBS guard message, got: {status}"
    );
    assert!(
        !app.world().resource::<NativeFilePickerState>().is_open(),
        "OS file dialog must not spawn in SBS 3D mode"
    );
}

#[test]
fn intake_lobby_scroll_handles_mouse_wheel_keyboard_buttons_and_clamping() {
    let mut app = App::new();
    app.add_message::<MouseWheel>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(bevy::app::Update, handle_intake_lobby_scroll);

    let mut computed = ComputedNode::default();
    computed.size = Vec2::new(520.0, 500.0);
    computed.content_size = Vec2::new(520.0, 920.0);
    computed.inverse_scale_factor = 1.0;

    let settings_pane = app
        .world_mut()
        .spawn((
            IntakeScrollPane::Settings,
            ScrollPosition::default(),
            computed,
            UiGlobalTransform::default(),
        ))
        .id();
    let down_btn = app
        .world_mut()
        .spawn((
            Button,
            IntakeButtonAction::ScrollSettingsDown,
            Interaction::None,
        ))
        .id();

    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Line,
        x: 0.0,
        y: -3.0,
        window: Entity::PLACEHOLDER,
        phase: bevy::input::touch::TouchPhase::Moved,
    });
    app.update();
    let y1 = app
        .world()
        .entity(settings_pane)
        .get::<ScrollPosition>()
        .unwrap()
        .y;
    assert!((y1 - 108.0).abs() < 1e-3, "expected 108px scroll, got {y1}");

    app.world_mut()
        .entity_mut(down_btn)
        .insert(Interaction::Pressed);
    app.update();
    let y2 = app
        .world()
        .entity(settings_pane)
        .get::<ScrollPosition>()
        .unwrap()
        .y;
    assert!((y2 - 248.0).abs() < 1e-3, "expected 248px scroll, got {y2}");
    app.world_mut()
        .entity_mut(down_btn)
        .insert(Interaction::None);

    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Pixel,
        x: 0.0,
        y: -900.0,
        window: Entity::PLACEHOLDER,
        phase: bevy::input::touch::TouchPhase::Moved,
    });
    app.update();
    let y_max = app
        .world()
        .entity(settings_pane)
        .get::<ScrollPosition>()
        .unwrap()
        .y;
    assert!(
        (y_max - 420.0).abs() < 1e-3,
        "expected clamp at 420px, got {y_max}"
    );

    app.world_mut().write_message(MouseWheel {
        unit: MouseScrollUnit::Pixel,
        x: 0.0,
        y: 900.0,
        window: Entity::PLACEHOLDER,
        phase: bevy::input::touch::TouchPhase::Moved,
    });
    app.update();
    let y_zero = app
        .world()
        .entity(settings_pane)
        .get::<ScrollPosition>()
        .unwrap()
        .y;
    assert_eq!(y_zero, 0.0);
}

#[test]
fn intake_armrest_alignment_supports_manual_tune_timed_capture_dual_grip_and_clean_exit() {
    let dir = tempdir().expect("tempdir");
    let mut app = App::new();
    app.insert_resource(ProfilePath(None))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            200,
        )))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_message::<LoadMediaCommand>()
        .add_message::<ChamberSfxEvent>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyXrPlugin {
                force_desktop: true,
            },
            ComplyDirectorPlugin,
        ))
        .insert_resource(LocalFileBrowserState::from_dir(dir.path().to_path_buf()))
        .init_resource::<NativeFilePickerState>()
        .init_resource::<IntakeConsentState>()
        .init_resource::<ArmrestCalibrationState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VisualizerConfig>()
        .add_systems(OnEnter(SessionState::IntakeLobby), enter_intake_lobby)
        .add_systems(
            bevy::app::Update,
            (
                handle_intake_lobby_interactions,
                handle_intake_armrest_alignment,
                refresh_intake_lobby_labels,
            )
                .chain()
                .before(comply_safety::ComplySet::XrTelemetry),
        )
        .add_systems(OnExit(SessionState::IntakeLobby), exit_intake_lobby);

    app.update();
    app.update();

    let ghost_count = app
        .world_mut()
        .query::<&ArmrestGhostPreview>()
        .iter(app.world())
        .count();
    assert_eq!(
        ghost_count, 2,
        "Expected left & right ArmrestGhostPreview entities"
    );

    click_button(&mut app, IntakeButtonAction::ArmrestWidthUp);
    click_button(&mut app, IntakeButtonAction::ArmrestHeightUp);
    click_button(&mut app, IntakeButtonAction::ArmrestDepthDown);
    {
        let comfort = app.world().resource::<ComfortConfig>();
        assert!((comfort.armrest_half_width_m - 0.46).abs() < 1e-4);
        assert!((comfort.armrest_height_m - 0.765).abs() < 1e-4);
        assert!((comfort.armrest_forward_z_m - (-0.36)).abs() < 1e-4);
        assert!(
            app.world()
                .resource::<ArmrestCalibrationState>()
                .show_preview
        );
    }
    {
        let mut q = app
            .world_mut()
            .query::<(&ArmrestGhostPreview, &Transform, &Visibility)>();
        for (ghost, tf, vis) in q.iter(app.world()) {
            let sx = if ghost.side == HandSide::Left {
                -1.0
            } else {
                1.0
            };
            assert_eq!(*vis, Visibility::Visible);
            assert!((tf.translation.x - sx * 0.46).abs() < 1e-4);
            assert!((tf.translation.y - 0.765).abs() < 1e-4);
            assert!((tf.translation.z - (-0.36)).abs() < 1e-4);
        }
    }

    click_button(&mut app, IntakeButtonAction::ResetArmrests);
    {
        let comfort = app.world().resource::<ComfortConfig>();
        assert!((comfort.armrest_half_width_m - 0.44).abs() < 1e-4);
        assert!((comfort.armrest_height_m - 0.745).abs() < 1e-4);
        assert!((comfort.armrest_forward_z_m - (-0.34)).abs() < 1e-4);
    }

    click_button(&mut app, IntakeButtonAction::AlignArmrestsToHands);
    assert!(
        app.world()
            .resource::<ArmrestCalibrationState>()
            .countdown_secs
            .is_some()
    );
    for _ in 0..14 {
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.right.tracked = true;
            snap.left.world_pose = Transform::from_xyz(-0.56, 0.68, -0.40);
            snap.right.world_pose = Transform::from_xyz(0.56, 0.68, -0.40);
        }
        app.update();
    }
    {
        let cal = app.world().resource::<ArmrestCalibrationState>();
        assert!(
            cal.countdown_secs.is_none(),
            "Countdown should finish after 2.5s"
        );
        let comfort = app.world().resource::<ComfortConfig>();
        assert!((comfort.armrest_half_width_m - 0.56).abs() < 1e-3);
        assert!((comfort.armrest_height_m - 0.624).abs() < 1e-3);
        assert!((comfort.armrest_forward_z_m - (-0.295)).abs() < 1e-3);
    }

    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Digit1);
        keys.press(KeyCode::Digit2);
    }
    for _ in 0..4 {
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.world_pose = Transform::from_xyz(-0.36, 0.86, -0.50);
            snap.right.world_pose = Transform::from_xyz(0.36, 0.86, -0.50);
        }
        app.update();
    }
    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::Digit1);
        keys.release(KeyCode::Digit2);
    }
    {
        let cal = app.world().resource::<ArmrestCalibrationState>();
        assert!(
            cal.dual_grip_latched,
            "Dual-grip capture should latch after 0.6s"
        );
        let comfort = app.world().resource::<ComfortConfig>();
        assert!((comfort.armrest_half_width_m - 0.36).abs() < 1e-3);
        assert!((comfort.armrest_height_m - (0.86 - 0.018 - 0.038)).abs() < 1e-3);
        assert!((comfort.armrest_forward_z_m - (-0.50 + 0.105)).abs() < 1e-3);
    }

    app.world_mut()
        .write_message(comply_director::RequestSessionTransition::to(
            SessionState::LockInSequence,
        ));
    app.update();
    app.update();
    let remaining_ghosts = app
        .world_mut()
        .query::<&ArmrestGhostPreview>()
        .iter(app.world())
        .count();
    assert_eq!(
        remaining_ghosts, 0,
        "ArmrestGhostPreview must despawn on lobby exit"
    );
}

#[test]
fn intake_form_contrast_collapsible_sections_readiness_checklist_and_clean_exit() {
    let light_base = KIOSK_FIELD_BG;
    let light_hover = compute_button_interaction_color(light_base, Interaction::Hovered);
    let light_press = compute_button_interaction_color(light_base, Interaction::Pressed);
    assert_eq!(
        compute_button_interaction_color(light_base, Interaction::None),
        light_base
    );
    assert!(light_hover.to_srgba().red < light_base.to_srgba().red);
    assert!(light_press.to_srgba().red < light_hover.to_srgba().red);

    let dark_base = KIOSK_ACCENT_STAMP;
    let dark_hover = compute_button_interaction_color(dark_base, Interaction::Hovered);
    let dark_press = compute_button_interaction_color(dark_base, Interaction::Pressed);
    assert!(dark_hover.to_srgba().green > dark_base.to_srgba().green);
    assert!(dark_press.to_srgba().green > dark_hover.to_srgba().green);

    let dir = tempdir().expect("tempdir");
    let audio = dir.path().join("clinical_intake_test.mp3");
    fs::write(&audio, b"fake mp3").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    {
        let mut q = app
            .world_mut()
            .query::<(&IntakeCollapsibleBody, &Node, &Visibility)>();
        let mut count = 0;
        for (_body, node, vis) in q.iter(app.world()) {
            assert_eq!(node.display, Display::None);
            assert_eq!(*vis, Visibility::Hidden);
            count += 1;
        }
        assert_eq!(count, 1, "Expected 1 collapsible Addendum A section");
    }

    click_button(&mut app, IntakeButtonAction::ToggleSectionPhoticAddendum);
    app.update();
    {
        let sec = app.world().resource::<IntakeFormSectionState>();
        assert!(sec.photic_addendum_open);
        let mut q = app
            .world_mut()
            .query::<(&IntakeCollapsibleBody, &Node, &Visibility)>();
        for (_body, node, vis) in q.iter(app.world()) {
            assert_eq!(node.display, Display::Flex);
            assert_eq!(*vis, Visibility::Inherited);
        }
        let header = label_text(&mut app, IntakeLabel::SectionPhoticHeader);
        assert!(
            header.contains("[-]") && header.contains("Locked"),
            "Expected expanded locked Addendum A badge, got: {header}"
        );
    }

    let read_checklist = |app: &mut App| -> (String, String) {
        (
            label_text(app, IntakeLabel::ChecklistMediaStatus),
            label_text(app, IntakeLabel::ChecklistSafetyStatus),
        )
    };
    let (m0, s0) = read_checklist(&mut app);
    assert!(m0.contains("Open-Ended Mode"), "got: {m0}");
    assert!(s0.starts_with("[X]"), "got: {s0}");

    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    app.update();
    let (m1, s1) = read_checklist(&mut app);
    assert!(m1.starts_with("[X]"), "got: {m1}");
    assert!(s1.starts_with("[ ]"), "got: {s1}");

    click_button(&mut app, IntakeButtonAction::ToggleExpandedHypnoAck);
    app.update();
    let (_, s2) = read_checklist(&mut app);
    assert!(s2.starts_with("[X]"), "got: {s2}");

    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
    let leaked = app
        .world_mut()
        .query::<&IntakeLobbyEntity>()
        .iter(app.world())
        .count();
    assert_eq!(
        leaked, 0,
        "All IntakeLobbyEntity nodes must despawn cleanly on start"
    );
}

#[test]
fn open_ended_no_media_session_starts_clears_media_respects_tier3_and_spawns_visualizer() {
    let dir = tempdir().expect("tempdir");
    let mp3 = dir.path().join("previous_session.mp3");
    fs::write(&mp3, b"dummy").expect("write dummy mp3");

    let mut app = App::new();
    app.insert_resource(ProfilePath(None))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<HypnoVisualizerMaterial>>()
        .init_resource::<Assets<CrtOscilloscopeMaterial>>()
        .init_resource::<Assets<YuvVideoMaterial>>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyXrPlugin {
                force_desktop: true,
            },
            comply_media::ComplyMediaPlugin::headless(),
            ComplyDirectorPlugin,
        ))
        .insert_resource(LocalFileBrowserState::from_dir(dir.path().to_path_buf()))
        .init_resource::<NativeFilePickerState>()
        .init_resource::<IntakeConsentState>()
        .init_resource::<IntakeFormSectionState>()
        .init_resource::<ArmrestCalibrationState>()
        .init_resource::<ReceptionWizardState>()
        .init_resource::<ReceptionLoungeState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VisualizerConfig>()
        .add_systems(OnEnter(SessionState::IntakeLobby), enter_intake_lobby)
        .add_systems(
            bevy::app::Update,
            (
                handle_intake_lobby_interactions,
                handle_reception_wizard_navigation,
                handle_intake_form_sections_and_readiness,
                sync_reception_wizard_ui,
                refresh_intake_lobby_labels,
            )
                .chain()
                .before(comply_safety::ComplySet::DirectorLogic)
                .run_if(bevy::state::condition::in_state(SessionState::IntakeLobby)),
        )
        .add_systems(OnExit(SessionState::IntakeLobby), exit_intake_lobby)
        .add_systems(
            OnEnter(SessionState::ConditioningActive),
            enter_conditioning_visualizer_view,
        );

    {
        let mut session = app.world_mut().resource_mut::<MediaSessionHandle>();
        session.path = Some(std::path::PathBuf::from("stale_vr180.mp4"));
        session.kind = comply_media::MediaKind::Vr180Sbs;
    }
    app.update();
    app.update();

    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    assert!(
        app.world()
            .resource::<LocalFileBrowserState>()
            .selected_file
            .is_some()
    );
    click_button(&mut app, IntakeButtonAction::ClearSelectedMedia);
    assert_eq!(
        app.world()
            .resource::<LocalFileBrowserState>()
            .selected_file,
        None
    );

    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    click_button(&mut app, IntakeButtonAction::CyclePhotosensitivityTier);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    click_button(&mut app, IntakeButtonAction::ToggleExpandedHypnoAck);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
    assert_eq!(
        *app.world().resource::<SessionMediaMode>(),
        SessionMediaMode::OpenEndedNoMedia
    );
    assert_eq!(
        app.world().resource::<MediaSessionHandle>().kind,
        comply_media::MediaKind::None
    );

    app.world_mut()
        .write_message(comply_director::SkipSequenceEvent);
    app.update();
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::ConditioningActive
    );
    assert_eq!(
        app.world_mut()
            .query::<&crate::visualizer::FocalVisualizerSurface>()
            .iter(app.world())
            .count(),
        1
    );
    assert_eq!(
        app.world_mut()
            .query::<&crate::video::FocalVideoSurface>()
            .iter(app.world())
            .count(),
        0
    );
}

#[test]
fn in_memory_audio_and_manual_sidecar_start_session_and_clear_cleanly() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    {
        let mut browser = app.world_mut().resource_mut::<LocalFileBrowserState>();
        browser.apply_picked_file(crate::file_browser::PickedLocalFile::AudioBytes {
            name: "web_session.wav".to_string(),
            bytes: vec![0u8; 64],
        });
        browser.apply_picked_file(crate::file_browser::PickedLocalFile::SidecarText {
            name: "web_session.comply.toml".to_string(),
            contents: "title = \"Web BYOM\"\n[[cues]]\ntime_sec = 0.0\ntext = \"Sink deeper\"\n"
                .to_string(),
        });
    }
    app.update();

    let selected_text = label_text(&mut app, IntakeLabel::SelectedFile);
    let sidecar_text = label_text(&mut app, IntakeLabel::AttachedSidecar);
    assert!(selected_text.contains("Local Browser RAM"));
    assert!(sidecar_text.contains("web_session.comply.toml"));

    click_button(&mut app, IntakeButtonAction::ClearSelectedMedia);
    app.update();
    {
        let browser = app.world().resource::<LocalFileBrowserState>();
        assert!(browser.selected_file.is_none());
        assert!(browser.selected_audio_bytes.is_none());
        assert!(browser.attached_sidecars.is_empty());
    }

    {
        let mut browser = app.world_mut().resource_mut::<LocalFileBrowserState>();
        browser.apply_picked_file(crate::file_browser::PickedLocalFile::AudioBytes {
            name: "web_session.mp3".to_string(),
            bytes: vec![0u8; 32],
        });
        browser.apply_picked_file(crate::file_browser::PickedLocalFile::SidecarText {
            name: "web_session.srt".to_string(),
            contents: "1\n00:00:00,000 --> 00:00:03,000\nAttached Cue\n".to_string(),
        });
    }
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();

    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
    assert_eq!(
        *app.world().resource::<SessionMediaMode>(),
        SessionMediaMode::AttachedMedia
    );
    assert_eq!(
        app.world().resource::<comply_media::CueTimeline>().kind,
        comply_media::SidecarKind::Srt
    );
    assert_eq!(
        app.world()
            .resource::<comply_media::CueTimeline>()
            .cues
            .len(),
        1
    );
}

#[test]
fn web_video_selection_auto_detects_projection_starts_video_and_restores_visualizer_after_unload() {
    let mut app = App::new();
    app.insert_resource(ProfilePath(None))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<HypnoVisualizerMaterial>>()
        .init_resource::<Assets<CrtOscilloscopeMaterial>>()
        .init_resource::<Assets<YuvVideoMaterial>>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyXrPlugin {
                force_desktop: true,
            },
            comply_media::ComplyMediaPlugin::headless(),
            ComplyDirectorPlugin,
        ))
        .init_resource::<LocalFileBrowserState>()
        .init_resource::<NativeFilePickerState>()
        .init_resource::<IntakeConsentState>()
        .init_resource::<IntakeFormSectionState>()
        .init_resource::<ArmrestCalibrationState>()
        .init_resource::<ReceptionWizardState>()
        .init_resource::<ReceptionLoungeState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VisualizerConfig>()
        .add_systems(OnEnter(SessionState::IntakeLobby), enter_intake_lobby)
        .add_systems(
            bevy::app::Update,
            (
                handle_intake_lobby_interactions,
                handle_reception_wizard_navigation,
                handle_intake_form_sections_and_readiness,
                sync_reception_wizard_ui,
                refresh_intake_lobby_labels,
            )
                .chain()
                .before(comply_safety::ComplySet::DirectorLogic)
                .run_if(bevy::state::condition::in_state(SessionState::IntakeLobby)),
        )
        .add_systems(OnExit(SessionState::IntakeLobby), exit_intake_lobby)
        .add_systems(
            OnEnter(SessionState::ConditioningActive),
            enter_conditioning_visualizer_view,
        )
        .add_systems(
            OnExit(SessionState::ConditioningActive),
            exit_conditioning_visualizer_view,
        );

    app.update();
    app.update();

    {
        let name = "session_180_SBS.mp4".to_string();
        app.world_mut()
            .resource_mut::<VideoProjectionConfig>()
            .apply_auto_detected(std::path::Path::new(&name));
        app.world_mut()
            .resource_mut::<LocalFileBrowserState>()
            .apply_picked_file(crate::file_browser::PickedLocalFile::WebVideo { name });
    }
    assert_eq!(
        app.world()
            .resource::<VideoProjectionConfig>()
            .spec
            .projection,
        comply_media::VideoProjectionMode::Dome180
    );
    assert_eq!(
        app.world().resource::<VideoProjectionConfig>().spec.stereo,
        comply_media::VideoStereoLayout::SideBySide
    );

    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        app.world().resource::<MediaSessionHandle>().kind,
        comply_media::MediaKind::Vr180Sbs
    );

    app.world_mut()
        .write_message(comply_director::SkipSequenceEvent);
    app.update();
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::ConditioningActive
    );
    assert_eq!(
        app.world_mut()
            .query::<&crate::video::FocalVideoSurface>()
            .iter(app.world())
            .count(),
        1
    );

    app.world_mut().write_message(MediaTransportCommand::Unload);
    app.world_mut()
        .write_message(comply_director::RequestSessionTransition::to(
            SessionState::PausedSafeOverlay,
        ));
    app.update();
    app.update();
    app.world_mut()
        .write_message(comply_director::RequestSessionTransition::to(
            SessionState::IntakeLobby,
        ));
    app.update();
    app.update();

    click_button(&mut app, IntakeButtonAction::ClearSelectedMedia);
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    app.world_mut()
        .write_message(comply_director::SkipSequenceEvent);
    app.update();
    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&crate::video::FocalVideoSurface>()
            .iter(app.world())
            .count(),
        0
    );
    assert_eq!(
        app.world_mut()
            .query::<&crate::visualizer::FocalVisualizerSurface>()
            .iter(app.world())
            .count(),
        1
    );
}

#[test]
fn drives_button_lists_devices_and_navigates_into_selected_drive() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    click_button(&mut app, IntakeButtonAction::BrowserDrives);
    app.update();

    {
        let browser = app.world().resource::<LocalFileBrowserState>();
        assert!(browser.viewing_drives);
        assert!(!browser.entries.is_empty());
        assert_eq!(browser.entries[0].kind, BrowserEntryKind::Drive);
    }

    assert_eq!(
        label_text(&mut app, IntakeLabel::CurrentDirectory),
        "Folder: Drives / Storage Devices"
    );
    let row0_text = label_text(&mut app, IntakeLabel::BrowserRowText(0));
    assert!(row0_text.starts_with("[DRIVE] "), "got: {row0_text}");

    let expected_drive = app.world().resource::<LocalFileBrowserState>().entries[0]
        .path
        .clone();
    click_button(&mut app, IntakeButtonAction::BrowserRow(0));
    app.update();

    let browser = app.world().resource::<LocalFileBrowserState>();
    assert!(!browser.viewing_drives);
    assert_eq!(browser.current_dir, expected_drive);
}

#[test]
fn painful_look_away_mode_requires_explicit_intake_consent_before_starting() {
    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    click_button(&mut app, IntakeButtonAction::CycleGazePunishment);
    assert_eq!(
        app.world().resource::<SessionDefaults>().gaze_punishment,
        GazePunishmentMode::Painful
    );
    assert!(
        !app.world()
            .resource::<IntakeConsentState>()
            .painful_punishment_acknowledged
    );

    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    click_button(&mut app, IntakeButtonAction::TogglePainfulPunishmentAck);
    assert!(
        app.world()
            .resource::<IntakeConsentState>()
            .painful_punishment_acknowledged
    );
    click_button(&mut app, IntakeButtonAction::ConfirmConsentAndStart);
    app.update();
    assert_eq!(
        *app.world().resource::<State<SessionState>>().get(),
        SessionState::LockInSequence
    );
}

#[test]
fn step4_vr_mirror_buttons_cycle_mode_framing_and_labels() {
    use comply_safety::{VrMirrorFraming, VrMirrorMode};

    let dir = tempdir().expect("tempdir");
    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());

    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_mode,
        VrMirrorMode::LeftEye
    );
    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_framing,
        VrMirrorFraming::FillCrop
    );
    assert!(label_text(&mut app, IntakeLabel::VrMirrorModeValue).contains("Left Eye"));
    assert!(label_text(&mut app, IntakeLabel::VrMirrorFramingValue).contains("Fill 16:9"));

    click_button(&mut app, IntakeButtonAction::CycleVrMirrorMode);
    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_mode,
        VrMirrorMode::RightEye
    );
    assert!(label_text(&mut app, IntakeLabel::VrMirrorModeValue).contains("Right Eye"));

    click_button(&mut app, IntakeButtonAction::CycleVrMirrorMode);
    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_mode,
        VrMirrorMode::StereoBoth
    );
    assert!(label_text(&mut app, IntakeLabel::VrMirrorModeValue).contains("Stereo Both"));

    click_button(&mut app, IntakeButtonAction::CycleVrMirrorMode);
    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_mode,
        VrMirrorMode::Off
    );
    assert!(label_text(&mut app, IntakeLabel::VrMirrorModeValue).contains("Off"));

    click_button(&mut app, IntakeButtonAction::ToggleVrMirrorFraming);
    assert_eq!(
        app.world().resource::<ComfortConfig>().vr_mirror_framing,
        VrMirrorFraming::FitFullEye
    );
    assert!(label_text(&mut app, IntakeLabel::VrMirrorFramingValue).contains("Full Eye FOV"));
}

#[test]
fn step6_copy_cli_arguments_exports_configured_session_to_clipboard_with_safety_notes() {
    let dir = tempdir().expect("tempdir");
    let media_path = dir.path().join("my session.mp3");
    fs::write(&media_path, b"audio").unwrap();

    let mut app = build_reception_wizard_test_app(dir.path().to_path_buf());
    let (sink, clipboard_log) = CliClipboardSink::in_memory();
    app.insert_resource(sink);

    // Navigate to Step 6 with Open-Ended Mode, Tier 3 unconfirmed, Painful unconfirmed, and Photic armed (RAM-only).
    for _ in 0..4 {
        click_button(&mut app, IntakeButtonAction::WizardNext);
    }
    app.world_mut()
        .resource_mut::<EntrainmentUnlockState>()
        .unlocked_for_session = true;
    app.world_mut()
        .resource_mut::<EntrainmentHeadsetConfig>()
        .enabled = true;
    app.world_mut()
        .resource_mut::<SafetyConfig>()
        .photosensitivity_tier = PhotosensitivityTier::ExpandedHypno;
    app.world_mut()
        .resource_mut::<SessionDefaults>()
        .gaze_punishment = GazePunishmentMode::Painful;
    app.world_mut()
        .resource_mut::<ChamberAmbienceConfig>()
        .binaural_preset = comply_dsp::BinauralBeatPreset::Theta5_5Hz;
    click_button(&mut app, IntakeButtonAction::WizardNext); // -> SignOff

    click_button(&mut app, IntakeButtonAction::CopyCliArguments);
    app.update();

    let entries = clipboard_log.lock().unwrap().clone();
    assert_eq!(entries.len(), 1);
    let first = &entries[0];
    assert!(first.contains("--no-media"));
    assert!(first.contains("--binaural theta"));
    assert!(first.contains("--safety-tier expanded"));
    assert!(first.contains("--gaze-punishment painful"));
    // Safety invariants: no photic unlock flags and no --skip-intake without checkboxes checked.
    assert!(!first.contains("photic"));
    assert!(!first.contains("--skip-intake"));
    assert!(!first.contains("--confirm-tier3"));
    assert!(!first.contains("--confirm-painful"));

    let status = label_text(&mut app, IntakeLabel::StatusLine);
    assert!(status.contains("RAM-only"));
    assert!(status.contains("--skip-intake omitted"));
    assert!(label_text(&mut app, IntakeLabel::CopyCliArgumentsLabel).contains("Copied"));

    // Confirm both consent gates and select a media file with a space -> full --skip-intake export with quotes.
    app.world_mut()
        .resource_mut::<LocalFileBrowserState>()
        .select_file(media_path.clone(), false);
    app.world_mut()
        .resource_mut::<IntakeConsentState>()
        .expanded_hypno_acknowledged = true;
    app.world_mut()
        .resource_mut::<IntakeConsentState>()
        .painful_punishment_acknowledged = true;
    click_button(&mut app, IntakeButtonAction::CopyCliArguments);
    app.update();

    let entries2 = clipboard_log.lock().unwrap().clone();
    assert_eq!(entries2.len(), 2);
    let second = &entries2[1];
    assert!(second.contains("--skip-intake"));
    assert!(second.contains("--confirm-tier3"));
    assert!(second.contains("--confirm-painful"));
    assert!(second.contains(&format!("\"{}\"", media_path.display())));
}
