pub mod cli_export;
pub mod clipboard;
pub mod handlers;
pub mod layout;
pub mod lobby;
pub mod room;
pub mod state;
pub mod step_chamber;
pub mod step_consent;
pub mod step_fit;
pub mod step_media;
pub mod step_modules;
pub mod step_welcome;
#[cfg(test)]
pub mod tests;
pub mod types;

pub use cli_export::{
    CliClipboardSink, CliExportResult, CliExportSnapshot, format_session_cli_args, shell_quote_arg,
};
pub use clipboard::{
    CLIPBOARD_GRAB_PROXIMITY_M, CLIPBOARD_HANDOFF_DURATION_SECS, CLIPBOARD_HANDOFF_START_PITCH_RAD,
    CLIPBOARD_HANDOFF_START_POS, CLIPBOARD_MAX_DIST_M, CLIPBOARD_MIN_DIST_M,
    CLIPBOARD_POKE_TOUCH_DIST_M, CLIPBOARD_REST_PITCH_RAD, CLIPBOARD_REST_POS,
    CLIPBOARD_SCALE_RATIO, CLIPBOARD_SHEET_HEIGHT_M, CLIPBOARD_SHEET_WIDTH_M,
    CLIPBOARD_STYLUS_ENGAGE_DIST_M, ReceptionClipboard, ReceptionClipboardDockedPen,
    ReceptionClipboardState, clamp_clipboard_parked_pose, spawn_reception_clipboard,
    transform_inverse_relative, update_reception_clipboard,
};
pub use handlers::{
    handle_reception_wizard_navigation, is_selected_file_video, sync_reception_dossier_labels,
    sync_reception_wizard_ui,
};
pub use layout::{spawn_reception_wizard_ui, spawn_reception_wizard_ui_for_mode};
pub use lobby::{
    CliExportReadParams, enter_intake_lobby, exit_intake_lobby, handle_intake_armrest_alignment,
    handle_intake_copy_cli_arguments, handle_intake_form_sections_and_readiness,
    handle_intake_lobby_interactions, handle_intake_lobby_scroll, handle_intake_mic_breath_toggle,
    handle_intake_photic_controls, persist_intiface_config_in_profile, poll_native_file_picker,
    refresh_intake_intiface_labels, refresh_intake_lobby_labels, refresh_intake_media_status_line,
    refresh_intake_photic_labels,
};
pub use room::{
    RECEPTION_KIOSK_CENTER, RECEPTION_LOUNGE_CLEAR_COLOR, RECEPTION_LOUNGE_MAX_DRAW_CALLS,
    RECEPTION_LOUNGE_TRIANGLE_BUDGET, ReceptionCorridorLight, ReceptionCorridorTransom,
    ReceptionHardwareLed, ReceptionHardwareLedKind, ReceptionKioskMount, ReceptionLoungeEntity,
    ReceptionLoungeState, animate_reception_lounge, reception_chamber_transom_color,
    spawn_reception_lounge,
};
pub use state::{
    MediaSourceChoice, ModulesTab, ReceptionChamberCard, ReceptionLocalMediaPanel,
    ReceptionMediaChoiceCard, ReceptionModulesTabButton, ReceptionModulesTabPane,
    ReceptionNavBackButton, ReceptionNavNextButton, ReceptionPainfulConsentGate, ReceptionStep,
    ReceptionStepBody, ReceptionStepRailPill, ReceptionTier3ConsentGate, ReceptionVideoFormatBlock,
    ReceptionWizardState,
};
pub use types::{
    ARMREST_CAPTURE_COUNTDOWN_SECS, ARMREST_DUAL_GRIP_HOLD_SECS, ARMREST_MANUAL_STEP_M,
    ArmrestCalibrationState, ArmrestGhostPreview, INTAKE_STUDIO_CLEAR_COLOR, IntakeButtonAction,
    IntakeButtonBaseColor, IntakeCollapsibleBody, IntakeConsentState, IntakeFormSection,
    IntakeFormSectionState, IntakeLabel, IntakeLobbyEntity, IntakeScrollPane,
    compute_button_interaction_color, environment_display_name, next_environment_id,
    photosensitivity_tier_label, photosensitivity_tier_notice,
};
