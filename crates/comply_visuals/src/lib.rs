pub mod aftercare;
pub mod chamber;
pub mod cognitive_overload_ui;
pub mod conditioning_hud;
pub mod conditioning_stage;
pub mod environments;
pub mod file_browser;
pub mod focus_lock_ui;
pub mod gaze_capture;
pub mod gaze_punishment_ui;
pub mod mantra;
pub mod mesh_kit;
pub mod nod_prompt_ui;
pub mod pause_overlay;
pub mod photic_visor;
pub mod procedural_materials;
pub mod pse_limiter;
pub mod reception;
pub mod resistance;
pub mod restraint_models;
pub mod safe_room;
pub mod stereo_compositor;
pub mod video;
pub mod video_projection;
pub mod visualizer;
pub mod vr_hands;
pub mod vr_mirror;
pub mod vr_world_ui;

use bevy::app::{App, Plugin, PreUpdate, Update};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::Res;
use bevy::state::condition::in_state;
use bevy::state::state::{OnEnter, OnExit, State};
use comply_director::SessionState;
use comply_safety::ComplySet;
use tracing::info;

pub use aftercare::{
    AFTERCARE_CLEAR_COLOR, AftercareAction, AftercareGroundingState, AftercareLabel,
    AftercareRoomEntity,
};
pub use chamber::{
    ChamberAnimationState, ChamberEntity, ChamberKeyLight, ChamberWallSegment,
    ConditioningVisorRig, HUE_DRIFT_RATE_PER_SEC, LockInHudEntity, LockInProgressFill,
    LockInSkipButton, LockInStatusLabel, MAX_CHAMBER_TRIANGLE_BUDGET, MAX_HUE_DRIFT_BLEND,
    MAX_SPATIAL_CREEP_M, RestraintPart, SPATIAL_CREEP_SPEED_M_S, apply_chamber_pacing_lighting,
    apply_unreliable_spatial_creep_and_hue_drift, compute_chamber_triangle_count,
    sync_chamber_audio_and_sfx, sync_gaze_punishment_audio,
};
pub use gaze_punishment_ui::{
    GazePunishmentBannerEntity, GazePunishmentBannerRoot, GazePunishmentBannerText,
};
pub use cognitive_overload_ui::{
    CognitiveOverloadImprintText, CognitiveOverloadLeftEyeHalo, CognitiveOverloadLeftMantraText,
    CognitiveOverloadRightEyeHalo, CognitiveOverloadRightMantraText, CognitiveOverloadVisualEntity,
};
pub use conditioning_hud::{
    BreathingPacerBarFill, ConditioningHudEntity, ConditioningHudFade, ConditioningHudLabel,
    FocalBreathingRing, MindDrainBarFill, MindDrainHudContainer,
};
pub use environments::{
    AcousticRing, AnalogVuNeedle, AuxCrtMonitorSurface, ClinicalChamberEnvironment,
    DollhouseHeartSconce, DollhouseSalonEnvironment, DroneCalibrationArm, DroneHiveEnvironment,
    DroneTelemetryBar, EnvironmentFactory, EnvironmentRegistry, EnvironmentSpawnContext,
    HiveHexCellStrip, KennelCageEnvironment, KennelHangingTag, KennelOverheadLamp,
    KennelProgressPip, MassageDiffuserMist, MassageParlorEnvironment, MassageSaltLamp,
    MassageShojiCoveLight, MassageTreatmentChime, MedicalFlowBobbin, MedicalIvDripChamber,
    MedicalIvDroplet, MedicalIvMeniscus, MedicalObservationGlass, MedicalSedationBar,
    MedicalSuiteEnvironment, MedicalSurgicalLampPod, MedicalWallClockHand, MonolithSlab,
    MonolithVoidEnvironment, PaddedCellCeilingDiffuser, PaddedCellEnvironment,
    PaddedCellObservationSlit, PaddedCellQuietnessBar, RetroCrtLabEnvironment, TapeReelWheel,
    VanityGlobeBulb, VuChannel, animate_drone_hive, animate_kennel_cage, animate_massage_parlor,
    animate_medical_suite, animate_padded_cell, animate_secondary_environments,
    animate_themed_chambers,
};

pub use file_browser::{
    BROWSER_PAGE_SIZE, BrowserEntry, BrowserEntryKind, LocalFileBrowserState,
    NativeFilePickerState, PickedLocalFile, is_supported_audio_filename, is_supported_media_file,
    is_supported_video_filename,
};
pub use focus_lock_ui::{
    FocusLockAimDotEntity, FocusLockChevronEntity, FocusLockRingEntity, FocusLockVisualEntity,
};
pub use gaze_capture::{
    CHAMBER_VIGNETTE_WGSL, ChamberVignetteSettings, GazeCaptureVisualsPlugin,
};
pub use conditioning_stage::{CONDITIONING_CLEAR_COLOR, ConditioningSessionEntity};
pub use mantra::{
    MantraDisplayEntity, MantraDisplayRoot, MantraTextContainer, MantraTextNode,
};
pub use mesh_kit::{
    build_beveled_cuboid, build_chamfered_arch_leg, build_clamshell_cuff_half,
    build_contoured_cushion, build_knurled_collar, build_swept_profile, chamfered_rect_profile,
    merge_meshes,
};
pub use nod_prompt_ui::{
    NodPromptCardRoot, NodPromptManualButton, NodPromptProgressFill, NodPromptTitleText,
    NodPromptUiEntity,
};
pub use pause_overlay::{PauseLabel, PauseOverlayAction, PauseOverlayEntity};
pub use photic_visor::{
    PHOTIC_VISOR_WGSL, PhoticVisorPassSet, PhoticVisorPlugin, PhoticVisorRuntime,
    PhoticVisorSettings,
};
pub use procedural_materials::{
    ProceduralSurfaceTextures, RestraintMaterialSet, RestraintTheme,
};
pub use pse_limiter::{PSE_LIMITER_WGSL, PseLimiterPassSet, PseLimiterPlugin, PseLimiterSettings};
pub use reception::{
    ARMREST_CAPTURE_COUNTDOWN_SECS, ARMREST_DUAL_GRIP_HOLD_SECS, ARMREST_MANUAL_STEP_M,
    ArmrestCalibrationState, ArmrestGhostPreview, CliClipboardSink, CliExportResult,
    CliExportSnapshot, INTAKE_STUDIO_CLEAR_COLOR, IntakeButtonAction, IntakeCollapsibleBody,
    IntakeConsentState, IntakeFormSection, IntakeFormSectionState, IntakeLabel, IntakeLobbyEntity,
    IntakeScrollPane, MediaSourceChoice, ModulesTab, RECEPTION_KIOSK_CENTER,
    RECEPTION_LOUNGE_CLEAR_COLOR, RECEPTION_LOUNGE_MAX_DRAW_CALLS,
    RECEPTION_LOUNGE_TRIANGLE_BUDGET, ReceptionChamberCard, ReceptionClipboard,
    ReceptionClipboardDockedPen, ReceptionClipboardState, ReceptionCorridorLight,
    ReceptionCorridorTransom, ReceptionHardwareLed, ReceptionHardwareLedKind, ReceptionKioskMount,
    ReceptionLocalMediaPanel, ReceptionLoungeEntity, ReceptionLoungeState,
    ReceptionMediaChoiceCard, ReceptionModulesTabButton, ReceptionModulesTabPane,
    ReceptionNavBackButton, ReceptionNavNextButton, ReceptionPainfulConsentGate, ReceptionStep,
    ReceptionStepBody, ReceptionStepRailPill, ReceptionTier3ConsentGate, ReceptionVideoFormatBlock,
    ReceptionWizardState, animate_reception_lounge, compute_button_interaction_color,
    environment_display_name, format_session_cli_args, handle_reception_wizard_navigation,
    is_selected_file_video, next_environment_id, photosensitivity_tier_label,
    photosensitivity_tier_notice, reception_chamber_transom_color, shell_quote_arg,
    spawn_reception_clipboard, spawn_reception_lounge, spawn_reception_wizard_ui,
    spawn_reception_wizard_ui_for_mode, sync_reception_dossier_labels, sync_reception_wizard_ui,
    update_reception_clipboard,
};
pub use resistance::{
    ARMREST_BUTTON_REACH_M, ARMREST_BUTTON_WORLD_POS, ArmrestReleaseButton3d, ArmrestReleaseCap3d,
    ArmrestReleaseUiButton, OverrideDeniedBanner, OverrideDeniedBannerText, RealityChoiceAction,
    RealityChoicePromptRoot, RealityResistButtonLabel, ResistanceBarFill, ResistanceBarLabel,
    ResistanceUiEntity, spawn_armrest_release_button_3d,
};
pub use restraint_models::{
    ArmrestLayout, ElasticRestraintTether, ElasticWristCuff, EntrainmentHeadsetRig,
    EntrainmentLightSealCowl, RestraintAnchorPost, RestraintStatusLed, armrest_anchor_eyelet_pos,
    build_elastic_tether_mesh, restraint_theme_for_environment, spawn_detailed_conditioning_chair,
    spawn_detailed_restraints, spawn_detailed_visor_gantry, spawn_entrainment_headset_rig,
    update_elastic_restraint_tethers, update_restraint_status_leds,
};
pub use safe_room::{
    DEFAULT_LOBBY_CLEAR_COLOR, SAFE_ROOM_CLEAR_COLOR, SafeRoomAction, SafeRoomEntity,
    SavedClearColor,
};
pub use stereo_compositor::{
    SBS_COMPOSITOR_WGSL, SbsCompositorTargets, SbsCompositorUniform, StereoCompositorCamera,
    StereoDesktopCompositorPlugin, StereoDesktopTargets, StereoUiCamera, StereoUiCursorState,
    compute_stereo_target_size, handle_stereo_desktop_hotkeys, remap_stereo_ui_pointer_interactions,
    remap_window_cursor_to_stereo_ui, setup_stereo_desktop_compositor,
};
pub use video::{
    DoubleBufferedNv12Surface, FocalVideoSurface, Nv12PlanePair, RightEyeVideoSurface,
    YUV_VIDEO_WGSL, YuvVideoMaterial, YuvVideoPlugin, YuvVideoUniform, create_nv12_plane_pair,
    spawn_focal_video_surface, sync_video_frames_to_gpu, sync_video_projection_overrides,
    upload_nv12_frame_to_back_buffer,
};
pub use video_projection::{
    DEFAULT_VR_DOME_RADIUS_M, ReactiveChamberLight, VideoBorderColorState, VideoProjectionConfig,
    build_curved_screen_mesh, build_flat_screen_mesh, build_spherical_dome_mesh,
    build_video_projection_mesh_and_transform, spawn_video_chamber_accent_lights,
    update_reactive_chamber_lights,
};
pub use visualizer::{
    CrtOscilloscopeMaterial, CrtOscilloscopeUniform, FocalVisualizerSurface,
    HypnoVisualizerMaterial, HypnoVisualizerPlugin, HypnoVisualizerUniform,
    MAX_FOCAL_CONVERGENCE_M, MIN_FOCAL_CONVERGENCE_M, VisualizerConfig, VisualizerMode,
    VisualizerPalette, pack_waveform_lr, spawn_focal_visualizer_surface,
};
pub use vr_hands::{
    MAX_VR_HANDS_TRIANGLE_BUDGET, VrHandAttached, VrHandGripCluster, VrHandIndexFinger,
    VrHandVisual, WristCuffSocket, attach_vr_hand_visuals, build_stylized_hand_meshes,
    update_vr_hand_visuals,
};
pub use vr_mirror::{
    VR_MIRROR_WGSL, VrMirrorCamera, VrMirrorCameraState, VrMirrorCaptureSource, VrMirrorPlugin,
    VrMirrorUniform, compute_vr_mirror_sample_uv, handle_vr_mirror_hotkeys, sync_vr_mirror_state,
};
pub use vr_world_ui::{
    VR_UI_PANEL_HEIGHT_M, VR_UI_PANEL_WIDTH_M, VR_UI_TEX_HEIGHT, VR_UI_TEX_WIDTH,
    VrClipboardStylus, VrLaserBeam, VrLaserReticle, VrUiCamera, VrUiPointerState,
    VrWorldUiPanel, VrWorldUiPlugin, intersect_ray_with_ui_panel, sync_vr_world_ui_panel_pose,
    update_vr_ui_laser_interactions,
};

fn in_chamber_lifecycle(state: Res<State<SessionState>>) -> bool {
    let s = *state.get();
    s.is_active_session() || s == SessionState::PausedSafeOverlay
}

/// Environments, custom WGSL shaders, lighting, Intake Lobby, chamber, aftercare, and safe room plugin.
#[derive(Default)]
pub struct ComplyVisualsPlugin;

impl Plugin for ComplyVisualsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            PseLimiterPlugin,
            PhoticVisorPlugin,
            GazeCaptureVisualsPlugin,
            HypnoVisualizerPlugin,
            YuvVideoPlugin,
            StereoDesktopCompositorPlugin,
            VrWorldUiPlugin,
            VrMirrorPlugin,
        ))
            .init_resource::<SavedClearColor>()
            .init_resource::<LocalFileBrowserState>()
            .init_resource::<NativeFilePickerState>()
            .init_resource::<IntakeConsentState>()
            .init_resource::<CliClipboardSink>()
            .init_resource::<IntakeFormSectionState>()
            .init_resource::<ArmrestCalibrationState>()
            .init_resource::<reception::ReceptionWizardState>()
            .init_resource::<reception::ReceptionLoungeState>()
            .init_resource::<reception::ReceptionClipboardState>()
            .init_resource::<EnvironmentRegistry>()
            .init_resource::<ChamberAnimationState>()
            .init_resource::<AftercareGroundingState>()
            .add_systems(
                PreUpdate,
                safe_room::handle_emergency_safeword_button.before(ComplySet::SafetyWatchdog),
            )
            // Intake Lobby studio & Reception kiosk UI
            .add_systems(
                OnEnter(SessionState::IntakeLobby),
                (
                    chamber::despawn_clinical_chamber,
                    conditioning_stage::exit_conditioning_visualizer_view,
                    safe_room::despawn_emergency_safeword_button,
                    reception::enter_intake_lobby,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    reception::poll_native_file_picker,
                    reception::handle_intake_lobby_interactions,
                    reception::handle_reception_wizard_navigation,
                    reception::handle_intake_form_sections_and_readiness,
                    reception::handle_intake_armrest_alignment,
                    reception::handle_intake_mic_breath_toggle,
                    reception::handle_intake_photic_controls,
                    reception::handle_intake_copy_cli_arguments,
                    reception::handle_intake_lobby_scroll,
                    reception::sync_reception_wizard_ui,
                    reception::sync_reception_dossier_labels,
                    reception::refresh_intake_lobby_labels,
                    reception::refresh_intake_media_status_line,
                    reception::refresh_intake_intiface_labels,
                    reception::refresh_intake_photic_labels,
                    reception::animate_reception_lounge,
                )
                    .chain()
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::IntakeLobby)),
            )
            .add_systems(
                OnExit(SessionState::IntakeLobby),
                reception::exit_intake_lobby,
            )
            .add_systems(
                Update,
                reception::update_reception_clipboard
                    .before(vr_world_ui::sync_vr_world_ui_panel_pose)
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_state(SessionState::IntakeLobby)),
            )
            .add_systems(
                Update,
                (
                    vr_hands::attach_vr_hand_visuals,
                    vr_hands::update_vr_hand_visuals,
                    chamber::sync_gaze_punishment_audio,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics),
            )
            // Flagship Clinical Conditioning Chamber & Lock-In Sequence
            .add_systems(
                OnEnter(SessionState::LockInSequence),
                (
                    reception::persist_intiface_config_in_profile,
                    chamber::enter_clinical_chamber,
                    safe_room::spawn_emergency_safeword_button,
                ),
            )
            .add_systems(
                Update,
                chamber::update_lock_in_hud
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::LockInSequence)),
            )
            .add_systems(
                OnExit(SessionState::LockInSequence),
                chamber::exit_lock_in_hud,
            )
            .add_systems(
                Update,
                (
                    chamber::sync_chamber_audio_and_sfx,
                    chamber::animate_clinical_chamber,
                    chamber::apply_unreliable_spatial_creep_and_hue_drift,
                    restraint_models::update_restraint_status_leds,
                    restraint_models::update_elastic_restraint_tethers,
                    environments::animate_secondary_environments,
                    environments::animate_themed_chambers,
                    environments::animate_drone_hive,
                    environments::animate_medical_suite,
                    environments::animate_padded_cell,
                    environments::animate_kennel_cage,
                    environments::animate_massage_parlor,
                    chamber::apply_chamber_pacing_lighting,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_chamber_lifecycle),
            )
            // Conditioning Active focal display, self-decluttering HUD, Mantra layer & Active Resistance
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                (
                    safe_room::spawn_emergency_safeword_button,
                    conditioning_stage::enter_conditioning_visualizer_view,
                    conditioning_hud::enter_conditioning_hud,
                    mantra::enter_mantra_display,
                    resistance::enter_active_resistance_ui,
                    focus_lock_ui::enter_focus_lock_visuals,
                    nod_prompt_ui::enter_nod_prompt_ui,
                    cognitive_overload_ui::enter_cognitive_overload_visuals,
                    gaze_punishment_ui::enter_gaze_punishment_ui,
                ),
            )
            .add_systems(
                Update,
                (
                    resistance::update_active_resistance_ui,
                    resistance::update_unreliable_reality_choice_prompt,
                    nod_prompt_ui::update_nod_prompt_ui,
                )
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::ConditioningActive)),
            )
            .add_systems(
                Update,
                (
                    conditioning_hud::update_conditioning_hud,
                    mantra::update_mantra_display,
                    focus_lock_ui::update_focus_lock_visuals,
                    focus_lock_ui::apply_desktop_focus_lock_pull,
                    cognitive_overload_ui::update_cognitive_overload_visuals,
                    gaze_punishment_ui::update_gaze_punishment_ui,
                )
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_state(SessionState::ConditioningActive)),
            )
            .add_systems(
                OnExit(SessionState::ConditioningActive),
                (
                    conditioning_hud::exit_conditioning_hud,
                    mantra::exit_mantra_display,
                    resistance::exit_active_resistance_ui,
                    focus_lock_ui::exit_focus_lock_visuals,
                    nod_prompt_ui::exit_nod_prompt_ui,
                    cognitive_overload_ui::exit_cognitive_overload_visuals,
                    gaze_punishment_ui::exit_gaze_punishment_ui,
                ),
            )
            .add_systems(
                Update,
                conditioning_stage::sync_sleep_idle_focal_visibility
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_state(SessionState::SleepFadeOut)),
            )
            // Awakening Sequence & Aftercare Room
            .add_systems(
                OnEnter(SessionState::AwakeningSequence),
                conditioning_stage::exit_conditioning_visualizer_view,
            )
            .add_systems(
                OnEnter(SessionState::AftercareRoom),
                (
                    chamber::despawn_clinical_chamber,
                    conditioning_stage::exit_conditioning_visualizer_view,
                    safe_room::despawn_emergency_safeword_button,
                    aftercare::enter_aftercare_room,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                aftercare::update_aftercare_room
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::AftercareRoom)),
            )
            .add_systems(
                OnExit(SessionState::AftercareRoom),
                aftercare::exit_aftercare_room,
            )
            // Emergency Safe Room
            .add_systems(
                OnEnter(SessionState::EmergencySafeRoom),
                (
                    chamber::despawn_clinical_chamber,
                    conditioning_stage::exit_conditioning_visualizer_view,
                    safe_room::despawn_emergency_safeword_button,
                    safe_room::enter_safe_room,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                safe_room::handle_safe_room_interactions
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::EmergencySafeRoom)),
            )
            .add_systems(
                OnExit(SessionState::EmergencySafeRoom),
                safe_room::exit_safe_room,
            )
            // Meta-Pause Overlay
            .add_systems(
                OnEnter(SessionState::PausedSafeOverlay),
                pause_overlay::enter_pause_overlay,
            )
            .add_systems(
                Update,
                (
                    pause_overlay::handle_pause_overlay_interactions,
                    pause_overlay::handle_pause_photic_controls,
                )
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::PausedSafeOverlay)),
            )
            .add_systems(
                OnExit(SessionState::PausedSafeOverlay),
                pause_overlay::exit_pause_overlay,
            );

        info!(target: "comply::visuals", "Initialized ComplyVisualsPlugin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::AppExit;
    use bevy::camera::ClearColor;
    use bevy::ecs::entity::Entity;
    use bevy::ecs::query::With;
    use bevy::input::ButtonInput;
    use bevy::input::keyboard::KeyCode;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::{NextState, State};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::ComplyDirectorPlugin;
    use comply_safety::{ComplySafetyPlugin, ProfilePath, SafewordInputState};
    use std::time::Duration;

    fn visuals_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(ClearColor(DEFAULT_LOBBY_CLEAR_COLOR))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<AppExit>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .init_resource::<SavedClearColor>()
            .add_systems(
                OnEnter(SessionState::EmergencySafeRoom),
                safe_room::enter_safe_room,
            )
            .add_systems(
                Update,
                safe_room::handle_safe_room_interactions
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::EmergencySafeRoom)),
            )
            .add_systems(
                OnExit(SessionState::EmergencySafeRoom),
                safe_room::exit_safe_room,
            )
            .add_systems(
                OnEnter(SessionState::PausedSafeOverlay),
                pause_overlay::enter_pause_overlay,
            )
            .add_systems(
                Update,
                (
                    pause_overlay::handle_pause_overlay_interactions,
                    pause_overlay::handle_pause_photic_controls,
                )
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::PausedSafeOverlay)),
            )
            .add_systems(
                OnExit(SessionState::PausedSafeOverlay),
                pause_overlay::exit_pause_overlay,
            );
        app
    }

    #[test]
    fn safe_room_spawns_bright_grounding_scene_and_cleans_up_on_return_to_lobby() {
        let mut app = visuals_test_app();

        // Boot into IntakeLobby.
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        // Trigger double-tap Escape safeword -> enters EmergencySafeRoom in 1 frame.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = false;

        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::EmergencySafeRoom
        );
        assert_eq!(
            app.world().resource::<ClearColor>().0,
            SAFE_ROOM_CLEAR_COLOR
        );
        let safe_room_count = app
            .world_mut()
            .query_filtered::<Entity, With<SafeRoomEntity>>()
            .iter(app.world())
            .count();
        assert!(
            safe_room_count > 0,
            "expected EmergencySafeRoom entities to be spawned"
        );

        // Press L to return to IntakeLobby -> cleans up all SafeRoom entities & restores ClearColor.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyL);
        app.update();

        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
        assert_eq!(
            app.world().resource::<ClearColor>().0,
            DEFAULT_LOBBY_CLEAR_COLOR
        );
        let remaining = app
            .world_mut()
            .query_filtered::<Entity, With<SafeRoomEntity>>()
            .iter(app.world())
            .count();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn pause_overlay_spawns_and_despawns_cleanly() {
        let mut app = visuals_test_app();

        app.update();
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::PausedSafeOverlay);
        app.update();

        let count = app
            .world_mut()
            .query_filtered::<Entity, With<PauseOverlayEntity>>()
            .iter(app.world())
            .count();
        assert!(count > 0, "expected PauseOverlayEntity nodes to spawn");

        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        let remaining = app
            .world_mut()
            .query_filtered::<Entity, With<PauseOverlayEntity>>()
            .iter(app.world())
            .count();
        assert_eq!(remaining, 0);
    }

    fn chamber_lifecycle_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(ClearColor(DEFAULT_LOBBY_CLEAR_COLOR))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<AppExit>()
            .add_message::<comply_media::MediaPlaybackEndedEvent>()
            .add_message::<comply_dsp::ChamberSfxEvent>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .init_resource::<bevy::asset::Assets<bevy::mesh::Mesh>>()
            .init_resource::<bevy::asset::Assets<bevy::image::Image>>()
            .init_resource::<bevy::asset::Assets<bevy::pbr::StandardMaterial>>()
            .init_resource::<bevy::asset::Assets<HypnoVisualizerMaterial>>()
            .init_resource::<bevy::asset::Assets<CrtOscilloscopeMaterial>>()
            .init_resource::<bevy::asset::Assets<YuvVideoMaterial>>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<VideoProjectionConfig>()
            .init_resource::<VideoBorderColorState>()
            .init_resource::<ChamberAnimationState>()
            .init_resource::<AftercareGroundingState>()
            .init_resource::<comply_media::MediaSessionHandle>()
            .init_resource::<comply_xr::PostureCalibration>()
            .init_resource::<comply_xr::XrInputSnapshot>()
            .add_systems(
                OnEnter(SessionState::IntakeLobby),
                (
                    chamber::despawn_clinical_chamber,
                    conditioning_stage::exit_conditioning_visualizer_view,
                )
                    .chain(),
            )
            .add_systems(
                OnEnter(SessionState::LockInSequence),
                chamber::enter_clinical_chamber,
            )
            .add_systems(
                Update,
                chamber::update_lock_in_hud
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::LockInSequence)),
            )
            .add_systems(OnExit(SessionState::LockInSequence), chamber::exit_lock_in_hud)
            .add_systems(
                Update,
                (
                    chamber::sync_chamber_audio_and_sfx,
                    chamber::sync_gaze_punishment_audio,
                    chamber::animate_clinical_chamber,
                )
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_chamber_lifecycle),
            )
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                conditioning_stage::enter_conditioning_visualizer_view,
            )
            .add_systems(
                Update,
                conditioning_stage::sync_sleep_idle_focal_visibility
                    .in_set(ComplySet::VisualAndHaptics)
                    .run_if(in_state(SessionState::SleepFadeOut)),
            )
            .add_systems(
                OnEnter(SessionState::AwakeningSequence),
                conditioning_stage::exit_conditioning_visualizer_view,
            )
            .add_systems(
                OnEnter(SessionState::AftercareRoom),
                (
                    chamber::despawn_clinical_chamber,
                    conditioning_stage::exit_conditioning_visualizer_view,
                    aftercare::enter_aftercare_room,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                aftercare::update_aftercare_room
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::AftercareRoom)),
            )
            .add_systems(OnExit(SessionState::AftercareRoom), aftercare::exit_aftercare_room);

        app.world_mut()
            .resource_mut::<comply_director::LockInConfig>()
            .duration_secs = 1.0;
        app.world_mut()
            .resource_mut::<comply_director::AwakeningConfig>()
            .duration_secs = 0.6;
        app.world_mut()
            .resource_mut::<comply_director::SleepFadeConfig>()
            .post_media_fade_secs = 0.6;
        app
    }

    #[test]
    fn full_session_lifecycle_aftercare_and_chamber_triangle_budget() {
        let mut app = chamber_lifecycle_test_app();
        app.world_mut()
            .resource_mut::<comply_xr::PostureCalibration>()
            .visor_distance_m = 2.35;

        // Boot into IntakeLobby.
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        // Start LockInSequence -> Clinical Chamber & Lock-In HUD spawn!
        app.world_mut().write_message(
            comply_director::RequestSessionTransition::to(SessionState::LockInSequence),
        );
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );

        let chamber_count = app
            .world_mut()
            .query_filtered::<Entity, With<ChamberEntity>>()
            .iter(app.world())
            .count();
        assert!(chamber_count > 15, "expected Clinical Chamber geometry");

        // Verify PCVR triangle budget (< 80,000 triangles).
        let tris = {
            let world = app.world_mut();
            let mut q = world.query_filtered::<&bevy::mesh::Mesh3d, With<ChamberEntity>>();
            let meshes = world.resource::<bevy::asset::Assets<bevy::mesh::Mesh>>();
            let mut total = 0usize;
            for m in q.iter(world) {
                if let Some(mesh) = meshes.get(&m.0) {
                    total += mesh
                        .indices()
                        .map(|i| i.len() / 3)
                        .unwrap_or_else(|| mesh.count_vertices() / 3);
                }
            }
            total
        };
        assert!(
            tris > 0 && tris < MAX_CHAMBER_TRIANGLE_BUDGET,
            "Chamber triangle count {tris} must be within 1..<{MAX_CHAMBER_TRIANGLE_BUDGET}"
        );

        // Advance through LockInSequence into ConditioningActive.
        for _ in 0..12 {
            app.update();
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );
        // Verify all 4 mechanical restraint latch SFX and visor servo fired during LockInSequence!
        {
            let anim = app.world().resource::<ChamberAnimationState>();
            assert_eq!(anim.lock_latches_fired, [true, true, true, true]);
            assert!(anim.lock_visor_servo_fired);
        }
        // Lock-In HUD despawned; focal visualizer spawned; visor lowered to calibrated 2.35m!
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<LockInHudEntity>>()
                .iter(app.world())
                .count(),
            0
        );
        assert!(
            app.world_mut()
                .query_filtered::<Entity, With<ConditioningSessionEntity>>()
                .iter(app.world())
                .count()
                > 0
        );
        let visor_tf = *app
            .world_mut()
            .query_filtered::<&bevy::transform::components::Transform, With<ConditioningVisorRig>>()
            .single(app.world())
            .expect("ConditioningVisorRig present");
        assert!((visor_tf.translation.y - comply_xr::DEFAULT_WORLD_EYE_ORIGIN.y).abs() < 0.05);
        assert!((visor_tf.translation.z - (-2.35)).abs() < 0.05);

        // Media finishes under Aftercare -> AwakeningSequence -> AftercareRoom!
        app.world_mut()
            .resource_mut::<comply_safety::SessionDefaults>()
            .end_behavior = comply_safety::EndBehavior::Aftercare;
        app.world_mut()
            .write_message(comply_media::MediaPlaybackEndedEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AwakeningSequence
        );

        for _ in 0..8 {
            app.update();
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AftercareRoom
        );
        // Verify all 4 hydraulic release latches and visor retraction servo fired during AwakeningSequence!
        {
            let anim = app.world().resource::<ChamberAnimationState>();
            assert_eq!(anim.unlock_latches_fired, [true, true, true, true]);
            assert!(anim.unlock_visor_servo_fired);
        }
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<ChamberEntity>>()
                .iter(app.world())
                .count(),
            0,
            "Chamber must despawn cleanly upon entering AftercareRoom"
        );
        assert!(
            app.world_mut()
                .query_filtered::<Entity, With<AftercareRoomEntity>>()
                .iter(app.world())
                .count()
                > 0
        );

        // Tap both triggers to confirm awareness, then press L to return to IntakeLobby.
        {
            let mut xr = app.world_mut().resource_mut::<comply_xr::XrInputSnapshot>();
            xr.left.trigger_pressed = true;
            xr.right.trigger_pressed = true;
        }
        app.update();
        assert!(
            app.world()
                .resource::<AftercareGroundingState>()
                .awareness_confirmed
        );

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyL);
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<AftercareRoomEntity>>()
                .iter(app.world())
                .count(),
            0
        );
    }

    #[test]
    fn dome_video_retracts_chamber_walls_and_sleep_fade_reaches_oled_black_idle() {
        let mut app = chamber_lifecycle_test_app();
        app.world_mut().resource_mut::<comply_media::MediaSessionHandle>().kind =
            comply_media::MediaKind::Vr180Sbs;
        app.world_mut()
            .resource_mut::<VideoProjectionConfig>()
            .spec
            .projection = comply_media::VideoProjectionMode::Dome180;
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<comply_safety::SessionDefaults>()
            .end_behavior = comply_safety::EndBehavior::SleepFade;
        app.world_mut().write_message(
            comply_director::RequestSessionTransition::to(SessionState::LockInSequence),
        );
        app.update();
        app.update();
        // Skip directly into ConditioningActive.
        app.world_mut().write_message(comply_director::SkipSequenceEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::ConditioningActive
        );

        // Advance ~1.2s -> chamber walls must smoothly retract for the 180° VR dome!
        for _ in 0..12 {
            app.update();
        }
        assert!(
            app.world().resource::<ChamberAnimationState>().wall_retract_t > 0.99,
            "Chamber walls must retract cleanly for 180°/360° VR domes"
        );

        // End media -> enters SleepFadeOut -> dims to pure #000000 OLED black & hides geometry!
        app.world_mut()
            .write_message(comply_media::MediaPlaybackEndedEvent);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::SleepFadeOut
        );

        for _ in 0..8 {
            app.update();
        }
        let progress = *app.world().resource::<comply_director::LifecycleProgress>();
        assert!(progress.sleep_low_power_idle);
        assert_eq!(progress.luminance_scale, 0.0);
        assert_eq!(progress.shader_velocity_scale, 0.0);
        assert_eq!(
            app.world().resource::<ClearColor>().0.to_linear(),
            bevy::color::Color::BLACK.to_linear()
        );

        // All chamber entities hidden during OLED low-power idle.
        for vis in app
            .world_mut()
            .query_filtered::<&bevy::camera::visibility::Visibility, With<ChamberEntity>>()
            .iter(app.world())
        {
            assert_eq!(*vis, bevy::camera::visibility::Visibility::Hidden);
        }
    }

    #[test]
    fn intake_two_step_photic_waiver_and_pause_kill_switch_work_end_to_end() {
        let mut app = chamber_lifecycle_test_app();
        app.init_resource::<LocalFileBrowserState>()
            .init_resource::<IntakeConsentState>()
            .add_systems(
                OnEnter(SessionState::IntakeLobby),
                reception::enter_intake_lobby,
            )
            .add_systems(
                Update,
                (
                    reception::handle_intake_photic_controls,
                    reception::refresh_intake_photic_labels,
                )
                    .chain()
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::IntakeLobby)),
            )
            .add_systems(
                OnExit(SessionState::IntakeLobby),
                reception::exit_intake_lobby,
            )
            .add_systems(
                OnEnter(SessionState::PausedSafeOverlay),
                pause_overlay::enter_pause_overlay,
            )
            .add_systems(
                Update,
                (
                    pause_overlay::handle_pause_overlay_interactions,
                    pause_overlay::handle_pause_photic_controls,
                )
                    .before(ComplySet::DirectorLogic)
                    .run_if(in_state(SessionState::PausedSafeOverlay)),
            )
            .add_systems(
                OnExit(SessionState::PausedSafeOverlay),
                pause_overlay::exit_pause_overlay,
            );
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        // Fresh launch must be strictly locked and disabled.
        assert!(!app.world().resource::<comply_safety::EntrainmentUnlockState>().unlocked_for_session);
        assert!(!app.world().resource::<comply_safety::EntrainmentHeadsetConfig>().enabled);

        // Trying to arm before completing the 2-step waiver must stay disabled.
        let toggle_entity = app
            .world_mut()
            .query::<(Entity, &IntakeButtonAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == IntakeButtonAction::TogglePhoticEnabled)
            .map(|(e, _)| e)
            .expect("TogglePhoticEnabled button should exist in IntakeLobby");
        app.world_mut()
            .entity_mut(toggle_entity)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        assert!(!app.world().resource::<comply_safety::EntrainmentHeadsetConfig>().enabled);
        app.world_mut()
            .entity_mut(toggle_entity)
            .insert(bevy::ui::Interaction::None);

        // Step 1: Acknowledge PSE medical warning.
        let ack_entity = app
            .world_mut()
            .query::<(Entity, &IntakeButtonAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == IntakeButtonAction::TogglePhoticWaiverAck)
            .map(|(e, _)| e)
            .expect("TogglePhoticWaiverAck button should exist");
        app.world_mut()
            .entity_mut(ack_entity)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        assert!(app.world().resource::<comply_safety::EntrainmentUnlockState>().waiver_acknowledged);
        assert!(!app.world().resource::<comply_safety::EntrainmentUnlockState>().unlocked_for_session);

        // Step 2: Hold `HoldPhoticUnlock` for >= 1.5s (`chamber_lifecycle_test_app` ticks 0.1s/frame).
        let hold_entity = app
            .world_mut()
            .query::<(Entity, &IntakeButtonAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == IntakeButtonAction::HoldPhoticUnlock)
            .map(|(e, _)| e)
            .expect("HoldPhoticUnlock button should exist");
        app.world_mut()
            .entity_mut(hold_entity)
            .insert(bevy::ui::Interaction::Pressed);
        for _ in 0..16 {
            app.update();
        }
        assert!(
            app.world().resource::<comply_safety::EntrainmentUnlockState>().unlocked_for_session,
            "Holding for 1.5s after acknowledgement must unlock session-only waiver"
        );

        // Now arming the visor succeeds!
        app.world_mut()
            .entity_mut(toggle_entity)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        assert!(app.world().resource::<comply_safety::EntrainmentHeadsetConfig>().enabled);

        // Enter ConditioningActive -> PausedSafeOverlay -> click instant "Disable Flashing Headset" kill switch.
        app.world_mut().write_message(
            comply_director::RequestSessionTransition::to(SessionState::LockInSequence),
        );
        app.update();
        app.update();
        app.world_mut().write_message(comply_director::SkipSequenceEvent);
        app.update();
        app.update();
        app.world_mut().write_message(
            comply_director::RequestSessionTransition::to(SessionState::PausedSafeOverlay),
        );
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::PausedSafeOverlay
        );

        let kill_btn = app
            .world_mut()
            .query::<(Entity, &PauseOverlayAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == PauseOverlayAction::DisablePhoticHeadset)
            .map(|(e, _)| e)
            .expect("DisablePhoticHeadset button must exist in PausedSafeOverlay");
        app.world_mut()
            .entity_mut(kill_btn)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        assert!(
            !app.world().resource::<comply_safety::EntrainmentHeadsetConfig>().enabled,
            "Pause overlay kill switch must immediately disable the flashing entrainment headset"
        );

        // FEAT-45 Pause overlay 1-click Gaze Enforcement kill switch clears mode & pause toggle cleanly.
        {
            let mut defaults = app.world_mut().resource_mut::<comply_safety::SessionDefaults>();
            defaults.gaze_punishment = comply_safety::GazePunishmentMode::Strict;
            defaults.pause_media_on_look_away = true;
        }
        let gaze_kill_btn = app
            .world_mut()
            .query::<(Entity, &PauseOverlayAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == PauseOverlayAction::DisableGazePunishment)
            .map(|(e, _)| e)
            .expect("DisableGazePunishment button must exist in PausedSafeOverlay");
        app.world_mut()
            .entity_mut(gaze_kill_btn)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        {
            let defaults = app.world().resource::<comply_safety::SessionDefaults>();
            assert_eq!(defaults.gaze_punishment, comply_safety::GazePunishmentMode::Off);
            assert!(!defaults.pause_media_on_look_away);
        }

        // FEAT-46 Pause overlay optional "Begin Aftercare Awakening" transitions into AwakeningSequence.
        let awaken_btn = app
            .world_mut()
            .query::<(Entity, &PauseOverlayAction)>()
            .iter(app.world())
            .find(|(_, a)| **a == PauseOverlayAction::BeginAftercareAwakening)
            .map(|(e, _)| e)
            .expect("BeginAftercareAwakening button must exist in PausedSafeOverlay");
        app.world_mut()
            .entity_mut(awaken_btn)
            .insert(bevy::ui::Interaction::Pressed);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AwakeningSequence
        );
    }

    #[test]
    fn custom_comfort_armrest_alignment_repositions_anchor_reels_and_release_button_across_all_chambers() {
        let mut custom_comfort = comply_safety::ComfortConfig::default();
        custom_comfort.armrest_half_width_m = 0.58;
        custom_comfort.armrest_height_m = 0.66;
        custom_comfort.armrest_forward_z_m = -0.46;
        let expected_layout = ArmrestLayout::from_comfort(&custom_comfort);

        for env_id in [
            comply_director::ENV_CLINICAL_CHAMBER,
            comply_director::ENV_RETRO_CRT_LAB,
            comply_director::ENV_MONOLITH_VOID,
            comply_director::ENV_DOLLHOUSE_SALON,
            comply_director::ENV_DRONE_HIVE,
            comply_director::ENV_MEDICAL_SUITE,
            comply_director::ENV_PADDED_CELL,
            comply_director::ENV_KENNEL_CAGE,
            comply_director::ENV_MASSAGE_PARLOR,
        ] {
            let mut app = chamber_lifecycle_test_app();
            app.add_systems(
                bevy::state::state::OnEnter(SessionState::ConditioningActive),
                resistance::enter_active_resistance_ui,
            );
            // Boot into IntakeLobby first so startup profile loading cannot overwrite our overrides.
            app.update();
            app.update();
            *app.world_mut().resource_mut::<comply_safety::ComfortConfig>() =
                custom_comfort.clone();
            app.world_mut()
                .resource_mut::<comply_safety::SessionDefaults>()
                .environment = env_id.to_string();
            app.world_mut().write_message(
                comply_director::RequestSessionTransition::to(SessionState::LockInSequence),
            );
            app.update();
            app.update();

            let posts: Vec<(comply_xr::HandSide, bevy::math::Vec3)> = app
                .world_mut()
                .query::<&RestraintAnchorPost>()
                .iter(app.world())
                .map(|p| (p.side, p.eyelet_world_pos))
                .collect();
            assert_eq!(
                posts.len(),
                2,
                "[{env_id}] Expected left & right RestraintAnchorPost"
            );
            for (side, pos) in posts {
                let expected = expected_layout.anchor_eyelet(side);
                assert!(
                    pos.distance(expected) < 1e-4,
                    "[{env_id}] {side:?} anchor eyelet {pos:?} did not match custom ArmrestLayout {expected:?}"
                );
            }

            let btn_pos = {
                // The physical 3D release button spawns on entering ConditioningActive.
                app.world_mut().write_message(comply_director::SkipSequenceEvent);
                app.update();
                app.update();
                assert_eq!(
                    *app.world().resource::<State<SessionState>>().get(),
                    SessionState::ConditioningActive,
                    "[{env_id}] expected ConditioningActive after skipping LockIn"
                );
                app.world_mut()
                    .query_filtered::<&bevy::transform::components::Transform, bevy::ecs::query::With<ArmrestReleaseButton3d>>()
                    .single(app.world())
                    .expect("ArmrestReleaseButton3d should exist in ConditioningActive")
                    .translation
            };
            let expected_btn = expected_layout.release_button_world_pos();
            assert!(
                btn_pos.distance(expected_btn) < 1e-4,
                "[{env_id}] ArmrestReleaseButton3d {btn_pos:?} did not match custom ArmrestLayout {expected_btn:?}"
            );
        }
    }

    #[test]
    fn all_shader_uniform_structs_preserve_16_byte_webgl2_alignment() {
        use bevy::render::render_resource::ShaderType;

        let checks: [(&str, u64); 7] = [
            (
                "HypnoVisualizerUniform",
                HypnoVisualizerUniform::min_size().get(),
            ),
            (
                "CrtOscilloscopeUniform",
                CrtOscilloscopeUniform::min_size().get(),
            ),
            (
                "ChamberVignetteSettings",
                ChamberVignetteSettings::min_size().get(),
            ),
            ("PseLimiterSettings", PseLimiterSettings::min_size().get()),
            ("PhoticVisorSettings", PhoticVisorSettings::min_size().get()),
            (
                "SbsCompositorUniform",
                SbsCompositorUniform::min_size().get(),
            ),
            ("YuvVideoUniform", YuvVideoUniform::min_size().get()),
        ];

        assert_eq!(
            PhoticVisorSettings::min_size().get(),
            64,
            "PhoticVisorSettings must stay 64 bytes (16-byte WebGL2 aligned)"
        );

        for (name, bytes) in checks {
            assert_eq!(
                bytes % 16,
                0,
                "{name} min_size ({bytes} bytes) must be 16-byte aligned for WebGL2 uniform buffers"
            );
        }
    }
}
