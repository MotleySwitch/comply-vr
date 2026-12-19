mod cli;

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use bevy::asset::AssetPlugin;
#[cfg(target_arch = "wasm32")]
use bevy::asset::AssetMetaCheck;
use bevy::log::{Level, LogPlugin};
use bevy::prelude::*;
use bevy::render::RenderPlugin;
#[cfg(not(target_arch = "wasm32"))]
use bevy::render::settings::{Backends, RenderCreation, WgpuSettings};
use bevy::window::{PresentMode, WindowResolution};
#[cfg(not(target_arch = "wasm32"))]
use bevy::window::{MonitorSelection, WindowMode};
#[cfg(not(target_arch = "wasm32"))]
use clap::Parser;
use tracing::info;

use cli::LaunchConfig;
use comply_director::{
    ComplyDirectorPlugin, LockInConfig, SessionMediaMode, SessionState, SkipIntakeOnBoot,
    UserMantraBank,
};
use comply_dsp::{ChamberAmbienceConfig, ComplyDspPlugin, MicBreathSyncConfig};
use comply_haptics::ComplyHapticsPlugin;
use comply_media::{ComplyMediaPlugin, LoadMediaCommand, MediaClock, MediaTransportCommand};
#[cfg(not(target_arch = "wasm32"))]
use comply_safety::ProfilePath;
use comply_safety::{
    ComfortConfig, ComplySafetyPlugin, GazePunishmentMode, IntifaceConfig, PhotosensitivityTier,
    PrivacyConfig, SafetyConfig, SessionDefaults, SessionDesignationConfig, load_profile_on_boot,
};
use comply_visuals::{
    ComplyVisualsPlugin, INTAKE_STUDIO_CLEAR_COLOR, IntakeConsentState, LocalFileBrowserState,
    VideoProjectionConfig, VisualizerConfig, VisualizerMode, VisualizerPalette,
    setup_stereo_desktop_compositor,
};
#[cfg(not(target_arch = "wasm32"))]
use comply_xr::resolve_backend_mode;
use comply_xr::{ComplyXrPlugin, XrBackendMode, configure_base_plugins};

fn resolve_launch_config() -> LaunchConfig {
    #[cfg(not(target_arch = "wasm32"))]
    {
        LaunchConfig::parse()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let search = web_sys::window()
            .and_then(|w| w.location().search().ok())
            .unwrap_or_default();
        cli::parse_launch_config_from_query_string(&search)
    }
}

fn main() {
    let launch_config = resolve_launch_config();
    let force_desktop = cfg!(target_arch = "wasm32") || launch_config.should_force_desktop();
    let custom_profile = launch_config.profile.clone();
    let video_backend = launch_config
        .video_backend
        .map(Into::into)
        .unwrap_or_default();

    #[cfg(not(target_arch = "wasm32"))]
    let primary_window = {
        let backend_mode = resolve_backend_mode(force_desktop);
        let window_mode = match launch_config.monitor {
            Some(idx) => WindowMode::BorderlessFullscreen(MonitorSelection::Index(idx)),
            None if launch_config.fullscreen => {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            }
            None => WindowMode::Windowed,
        };
        Window {
            title: "COMPLY // VR".into(),
            mode: window_mode,
            resolution: WindowResolution::new(1280, 720),
            present_mode: resolve_primary_window_present_mode(backend_mode),
            ..default()
        }
    };

    #[cfg(target_arch = "wasm32")]
    let primary_window = Window {
        title: "COMPLY // VR".into(),
        canvas: Some("#comply-canvas".into()),
        fit_canvas_to_parent: true,
        prevent_default_event_handling: true,
        resolution: WindowResolution::new(1280, 720),
        present_mode: PresentMode::AutoVsync,
        ..default()
    };

    #[cfg(not(target_arch = "wasm32"))]
    let asset_plugin = AssetPlugin {
        file_path: resolve_assets_dir(),
        ..default()
    };

    #[cfg(target_arch = "wasm32")]
    let asset_plugin = AssetPlugin {
        file_path: "assets".into(),
        meta_check: AssetMetaCheck::Never,
        ..default()
    };

    let base_plugins = DefaultPlugins
        .set(asset_plugin)
        .set(default_render_plugin(force_desktop))
        .set(WindowPlugin {
            primary_window: Some(primary_window),
            ..default()
        })
        .set(LogPlugin {
            level: Level::INFO,
            filter: "info,wgpu_core=warn,wgpu_hal=warn,naga=warn".into(),
            ..default()
        });

    let mut app = App::new();
    app.insert_resource(ClearColor(INTAKE_STUDIO_CLEAR_COLOR))
        .insert_resource(launch_config)
        .add_plugins(configure_base_plugins(base_plugins, force_desktop))
        .add_plugins((
            ComplySafetyPlugin,
            ComplyXrPlugin { force_desktop },
            ComplyMediaPlugin::default().with_video_backend(video_backend),
            ComplyDspPlugin,
            ComplyDirectorPlugin,
            ComplyVisualsPlugin,
            ComplyHapticsPlugin,
        ));
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(profile_override) = custom_profile {
        app.insert_resource(ProfilePath(Some(profile_override)));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = custom_profile;
    app.add_systems(
        Startup,
        (
            apply_cli_overrides_on_startup.after(load_profile_on_boot),
            apply_cli_audio_and_skip_intake_on_startup
                .after(apply_cli_overrides_on_startup)
                .before(setup_stereo_desktop_compositor),
            log_bootstrap_ready,
        ),
    )
    .add_systems(OnEnter(SessionState::IntakeLobby), log_entered_intake_lobby)
    .add_systems(
        Update,
        conditioning_dev_hotkeys.run_if(in_state(SessionState::ConditioningActive)),
    )
    .run();
}

#[allow(dead_code)]
fn resolve_primary_window_present_mode(backend: XrBackendMode) -> PresentMode {
    match backend {
        // Never let a 60 Hz desktop monitor VSync block OpenXR HMD frame pacing (FEAT-57).
        XrBackendMode::OpenXr => PresentMode::AutoNoVsync,
        XrBackendMode::DesktopSimulator => PresentMode::AutoVsync,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn default_render_plugin(force_desktop: bool) -> RenderPlugin {
    // On Windows desktop mode, prefer DX12 unless WGPU_BACKEND is explicitly overridden
    // to avoid implicit Vulkan overlay layers and swapchain semaphore/layout glitches.
    // OpenXR mode retains Vulkan as required by `bevy_mod_openxr`.
    let prefer_windows_dx12 = cfg!(target_os = "windows")
        && resolve_backend_mode(force_desktop) == XrBackendMode::DesktopSimulator
        && std::env::var_os("WGPU_BACKEND").is_none();

    if prefer_windows_dx12 {
        RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                backends: Some(Backends::DX12),
                ..default()
            })),
            ..default()
        }
    } else {
        RenderPlugin::default()
    }
}

#[cfg(target_arch = "wasm32")]
fn default_render_plugin(_force_desktop: bool) -> RenderPlugin {
    RenderPlugin::default()
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_assets_dir() -> String {
    // Return an absolute path so Bevy's AssetPlugin does not re-root relative paths under CARGO_MANIFEST_DIR.
    if let Ok(cwd) = std::env::current_dir() {
        let cwd_assets = cwd.join("assets");
        if cwd_assets.is_dir() {
            return cwd_assets.to_string_lossy().into_owned();
        }
    }
    let workspace_assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    if workspace_assets.is_dir() {
        return workspace_assets.to_string_lossy().into_owned();
    }
    "assets".to_string()
}

fn log_bootstrap_ready(config: Res<LaunchConfig>, backend: Res<XrBackendMode>) {
    info!(
        target: "comply::app",
        ?backend,
        desktop_flag = config.desktop,
        media = ?config.media,
        environment_override = ?config.environment,
        "COMPLY // VR bootstrap ready"
    );
}

/// Applies CLI overrides deterministically in `Startup` strictly AFTER `load_profile_on_boot`
/// and BEFORE `setup_stereo_desktop_compositor` so SBS/TB launches allocate targets immediately
/// without a 2D-to-SBS startup flash and `LocalFileBrowserState` is seeded before IntakeLobby enters.
#[allow(clippy::too_many_arguments)]
fn apply_cli_overrides_on_startup(
    config: Res<LaunchConfig>,
    mut comfort: ResMut<ComfortConfig>,
    mut intiface: ResMut<IntifaceConfig>,
    privacy: Res<PrivacyConfig>,
    mut visualizer_config: ResMut<VisualizerConfig>,
    mut session_defaults: ResMut<SessionDefaults>,
    mut lock_in_cfg: ResMut<LockInConfig>,
    mut browser: ResMut<LocalFileBrowserState>,
    mut video_projection: ResMut<VideoProjectionConfig>,
) {
    if let Some(stereo_mode) = config.resolved_stereo_mode() {
        comfort.stereo_desktop_mode = stereo_mode;
    }
    if let Some(mirror_mode) = config.resolved_vr_mirror_mode() {
        comfort.vr_mirror_mode = mirror_mode;
    }
    if let Some(mirror_framing) = config.vr_mirror_framing {
        comfort.vr_mirror_framing = mirror_framing.into();
    }
    if let Some(ipd) = config.ipd_mm
        && ipd.is_finite()
    {
        comfort.ipd_mm = ipd.clamp(52.0, 76.0);
    }
    if let Some(stretch_m) = config.restraint_stretch_m
        && stretch_m.is_finite()
    {
        comfort.restraint_max_stretch_m = stretch_m.clamp(0.15, 0.60);
    }
    if let Some(w) = config.armrest_half_width
        && w.is_finite()
    {
        comfort.armrest_half_width_m = w.clamp(
            comply_safety::MIN_ARMREST_HALF_WIDTH_M,
            comply_safety::MAX_ARMREST_HALF_WIDTH_M,
        );
    }
    if let Some(h) = config.armrest_height
        && h.is_finite()
    {
        comfort.armrest_height_m = h.clamp(
            comply_safety::MIN_ARMREST_HEIGHT_M,
            comply_safety::MAX_ARMREST_HEIGHT_M,
        );
    }
    if let Some(d) = config.armrest_depth
        && d.is_finite()
    {
        comfort.armrest_forward_z_m = d.clamp(
            comply_safety::MIN_ARMREST_FORWARD_Z_M,
            comply_safety::MAX_ARMREST_FORWARD_Z_M,
        );
    }
    if config.swap_eyes {
        comfort.swap_stereo_eyes = true;
    }
    if let Some(posture) = config.posture {
        comfort.default_posture = posture.into();
    }
    if config.intiface {
        intiface.enabled = true;
    }
    if let Some(url) = config
        .intiface_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        intiface.endpoint = url.to_string();
        intiface.enabled = true;
    }
    if let Some(env_override) = config
        .environment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let resolved = comply_director::resolve_environment_descriptor(env_override);
        if resolved.id == env_override {
            session_defaults.environment = env_override.to_string();
        } else {
            tracing::warn!(
                target: "comply::app",
                environment = env_override,
                fallback = resolved.id,
                "Unknown --env preset name; keeping profile default"
            );
        }
    }
    if let Some(mode) = config.mode {
        session_defaults.conditioning_mode = mode.into();
    }
    if let Some(end_behavior) = config.end_behavior {
        session_defaults.end_behavior = end_behavior.into();
    }
    if config.skip_lock_in {
        lock_in_cfg.duration_secs = 0.01;
    }
    if let Some(drift) = config.reality_drift {
        session_defaults.unreliable_reality = drift.into();
    }
    if let Some(focus) = config.focus_lock {
        session_defaults.focus_lock = focus.into();
    }
    if let Some(drain) = config.mind_drain {
        session_defaults.mind_drain = drain.into();
    }
    if let Some(frac) = config.fractionation {
        session_defaults.fractionation = frac.into();
    }
    if let Some(nods) = config.nod_prompts {
        session_defaults.nod_compliance = nods.into();
    }
    if let Some(overload) = config.cognitive_overload {
        session_defaults.cognitive_overload = overload.into();
    }
    if let Some(gaze_punishment) = config.gaze_punishment {
        session_defaults.gaze_punishment = gaze_punishment.into();
    }
    if config.pause_on_look_away {
        session_defaults.pause_media_on_look_away = true;
    }
    if let Some(gpi) = config.gaze_punishment_intiface {
        session_defaults.gaze_punishment_intiface_mode = gpi.into();
    }

    // Hydrate audio-only visualizer defaults from `profile.toml` before applying CLI overrides.
    if let Some(mode) = VisualizerMode::from_name(&session_defaults.visualizer_mode) {
        visualizer_config.mode = mode;
    }
    if let Some(palette) = VisualizerPalette::from_name(&session_defaults.visualizer_palette) {
        visualizer_config.apply_palette(palette);
    }
    visualizer_config.spiral_inward = session_defaults.spiral_inward;
    if let Some(dir) = config.spiral_direction {
        let inward = dir.is_inward();
        visualizer_config.spiral_inward = inward;
        session_defaults.spiral_inward = inward;
    }

    if let Some(vis_override) = config
        .visualizer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(mode) = VisualizerMode::from_name(vis_override) {
            visualizer_config.mode = mode;
            session_defaults.visualizer_mode = mode.slug().to_string();
        } else {
            tracing::warn!(
                target: "comply::app",
                visualizer = vis_override,
                "Unknown --visualizer preset name; keeping profile default"
            );
        }
    }
    if let Some(pal_override) = config
        .palette
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(palette) = VisualizerPalette::from_name(pal_override) {
            visualizer_config.apply_palette(palette);
            session_defaults.visualizer_palette = palette.slug().to_string();
        } else {
            tracing::warn!(
                target: "comply::app",
                palette = pal_override,
                "Unknown --palette preset name; keeping profile default"
            );
        }
    }

    if config.no_media {
        browser.selected_file = None;
        info!(
            target: "comply::app",
            "CLI --no-media active; cleared preloaded/remembered media for Open-Ended Mode"
        );
    } else if let Some(path) = config.media.clone() {
        if !path.is_file() {
            tracing::warn!(
                target: "comply::app",
                path = %path.display(),
                "CLI --media path does not exist or is not a readable file"
            );
        } else {
            video_projection.apply_auto_detected(&path);
            info!(
                target: "comply::app",
                path = %path.display(),
                projection = video_projection.spec.projection.label(),
                stereo = video_projection.spec.stereo.label(),
                "Pre-selected CLI --media asset in IntakeLobby"
            );
            browser.select_file(path, privacy.remember_recent_files);
        }
    }
    if let Some(proj) = config.video_projection {
        video_projection.spec.projection = proj.into();
    }
    if let Some(stereo) = config.video_stereo {
        video_projection.spec.stereo = stereo.into();
    }
}

/// Applies remaining Reception CLI flags (safety tier, audio bed/synth, mantras, hardware) and
/// validates `--skip-intake` safety & consent preconditions on startup (`FEAT-61`).
#[allow(clippy::too_many_arguments)]
fn apply_cli_audio_and_skip_intake_on_startup(
    config: Res<LaunchConfig>,
    mut safety: ResMut<SafetyConfig>,
    mut comfort: ResMut<ComfortConfig>,
    session_defaults: Res<SessionDefaults>,
    mut ambience: ResMut<ChamberAmbienceConfig>,
    mut mantra_bank: ResMut<UserMantraBank>,
    mut mic_breath: ResMut<MicBreathSyncConfig>,
    mut intiface: ResMut<IntifaceConfig>,
    mut designation: ResMut<SessionDesignationConfig>,
    mut consent: ResMut<IntakeConsentState>,
    mut skip_intake: ResMut<SkipIntakeOnBoot>,
    mut media_mode: ResMut<SessionMediaMode>,
    mut load_media: MessageWriter<LoadMediaCommand>,
    mut transport: MessageWriter<MediaTransportCommand>,
) {
    if let Some(tier) = config.safety_tier {
        safety.photosensitivity_tier = tier.into();
    }
    if let Some(hum) = config.chamber_hum {
        ambience.hum_enabled = hum.as_bool();
    }
    if let Some(noise) = config.noise_bed {
        ambience.noise_mode = noise.into();
    }
    if let Some(binaural) = config.binaural {
        ambience.binaural_preset = binaural.into();
    }
    if let Some(gain) = config.synth_gain
        && gain.is_finite()
    {
        ambience.synth_gain = gain.clamp(0.0, 1.0);
    }
    if let Some(bank) = config.mantra_bank {
        mantra_bank.preset = bank.into();
    }
    if let Some(style) = config.mantra_style {
        mantra_bank.style = style.into();
    }
    if let Some(mic) = config.mic_breath {
        mic_breath.enabled = mic.as_bool();
    }
    if let Some(drive) = config.intiface_drive {
        intiface.drive_mode = drive.into();
    }
    if let Some(cap) = config.intiface_cap
        && cap.is_finite()
    {
        intiface.max_intensity_cap = cap.clamp(0.05, 1.0);
    }
    if let Some(elastic) = config.elastic_haptics {
        comfort.enable_elastic_restraint_haptics = elastic.as_bool();
    }
    if let Some(raw_desig) = config.designation.as_deref() {
        designation.set_custom(raw_desig);
    }

    if !config.skip_intake {
        skip_intake.0 = false;
        return;
    }

    if safety.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno && !config.confirm_tier3 {
        skip_intake.0 = false;
        consent.pending_boot_jump_to_sign_off = true;
        consent.pending_boot_notice = Some(
            "--skip-intake blocked: Tier 3 Expanded Hypno requires --confirm-tier3 or Step 6 consent confirmation."
                .to_string(),
        );
        tracing::warn!(
            target: "comply::app",
            "Refusing --skip-intake without --confirm-tier3 for Tier 3 Expanded Hypno"
        );
        return;
    }

    if session_defaults.gaze_punishment == GazePunishmentMode::Painful && !config.confirm_painful {
        skip_intake.0 = false;
        consent.pending_boot_jump_to_sign_off = true;
        consent.pending_boot_notice = Some(
            "--skip-intake blocked: Painful Look-Away Mode requires --confirm-painful or Step 6 consent confirmation."
                .to_string(),
        );
        tracing::warn!(
            target: "comply::app",
            "Refusing --skip-intake without --confirm-painful for Painful Look-Away Mode"
        );
        return;
    }

    if !config.no_media
        && let Some(path) = config.media.as_deref()
    {
        if !path.is_file() {
            skip_intake.0 = false;
            consent.pending_boot_notice = Some(format!(
                "--skip-intake blocked: --media file not found or unreadable ({}).",
                path.display()
            ));
            tracing::warn!(
                target: "comply::app",
                path = %path.display(),
                "Refusing --skip-intake because --media path is missing"
            );
            return;
        }
        consent.expanded_hypno_acknowledged = config.confirm_tier3;
        consent.painful_punishment_acknowledged = config.confirm_painful;
        *media_mode = SessionMediaMode::AttachedMedia;
        load_media.write(LoadMediaCommand {
            path: path.to_path_buf(),
            autoplay: true,
        });
        skip_intake.0 = true;
        info!(
            target: "comply::app",
            path = %path.display(),
            "--skip-intake active: preloading media and launching directly into LockInSequence"
        );
        return;
    }

    consent.expanded_hypno_acknowledged = config.confirm_tier3;
    consent.painful_punishment_acknowledged = config.confirm_painful;
    *media_mode = SessionMediaMode::OpenEndedNoMedia;
    transport.write(MediaTransportCommand::Unload);
    skip_intake.0 = true;
    info!(
        target: "comply::app",
        "--skip-intake active: launching Open-Ended Mode directly into LockInSequence"
    );
}

fn log_entered_intake_lobby(
    safety: Res<SafetyConfig>,
    comfort: Res<ComfortConfig>,
    session_defaults: Res<SessionDefaults>,
    visualizer_config: Res<VisualizerConfig>,
) {
    info!(
        target: "comply::app",
        state = ?SessionState::IntakeLobby,
        tier = ?safety.photosensitivity_tier,
        posture = ?comfort.default_posture,
        environment = %session_defaults.environment,
        visualizer = visualizer_config.mode.label(),
        "Entered IntakeLobby"
    );
}

fn conditioning_dev_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    clock: Res<MediaClock>,
    mut visualizer: ResMut<VisualizerConfig>,
    mut session_defaults: ResMut<SessionDefaults>,
    mut video_projection: ResMut<VideoProjectionConfig>,
    mut transport: MessageWriter<MediaTransportCommand>,
) {
    if keys.just_pressed(KeyCode::KeyV) {
        visualizer.mode = visualizer.mode.next();
        session_defaults.visualizer_mode = visualizer.mode.slug().to_string();
        info!(
            target: "comply::app",
            visualizer = visualizer.mode.label(),
            "Switched procedural visualizer mode"
        );
    } else if keys.just_pressed(KeyCode::KeyB) {
        visualizer.cycle_palette();
        session_defaults.visualizer_palette = visualizer.palette.slug().to_string();
        info!(
            target: "comply::app",
            palette = visualizer.palette.label(),
            "Switched procedural visualizer palette"
        );
    } else if keys.just_pressed(KeyCode::KeyJ) {
        video_projection.cycle_projection();
        info!(
            target: "comply::app",
            projection = video_projection.spec.projection.label(),
            "Switched video projection mode"
        );
    } else if keys.just_pressed(KeyCode::KeyK) {
        video_projection.cycle_stereo();
        info!(
            target: "comply::app",
            stereo = video_projection.spec.stereo.label(),
            "Switched video stereo layout"
        );
    } else if keys.just_pressed(KeyCode::KeyP) {
        transport.write(MediaTransportCommand::TogglePlayPause);
    } else if keys.just_pressed(KeyCode::ArrowRight) {
        transport.write(MediaTransportCommand::SeekSecs(clock.position_secs() + 5.0));
    } else if keys.just_pressed(KeyCode::ArrowLeft) {
        transport.write(MediaTransportCommand::SeekSecs(
            (clock.position_secs() - 5.0).max(0.0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openxr_mode_uses_non_blocking_present_mode_while_desktop_uses_vsync() {
        assert_eq!(
            resolve_primary_window_present_mode(XrBackendMode::OpenXr),
            PresentMode::AutoNoVsync
        );
        assert_eq!(
            resolve_primary_window_present_mode(XrBackendMode::DesktopSimulator),
            PresentMode::AutoVsync
        );
    }

    fn build_startup_cli_test_app(launch: LaunchConfig) -> App {
        use bevy::state::app::StatesPlugin;

        let mut app = App::new();
        app.insert_resource(launch)
            .insert_resource(ProfilePath(None))
            .init_resource::<VideoProjectionConfig>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<LocalFileBrowserState>()
            .init_resource::<IntakeConsentState>()
            .init_resource::<ChamberAmbienceConfig>()
            .init_resource::<MicBreathSyncConfig>()
            .add_message::<LoadMediaCommand>()
            .add_message::<MediaTransportCommand>()
            .add_plugins((StatesPlugin, ComplySafetyPlugin, ComplyDirectorPlugin))
            .add_systems(
                Startup,
                (
                    apply_cli_overrides_on_startup.after(load_profile_on_boot),
                    apply_cli_audio_and_skip_intake_on_startup
                        .after(apply_cli_overrides_on_startup),
                ),
            );
        app
    }

    #[test]
    fn skip_intake_launches_open_ended_and_media_and_blocks_unconfirmed_consent_or_missing_media() {
        use clap::Parser;

        // 1. --skip-intake --no-media -> boots directly into LockInSequence in OpenEndedNoMedia mode.
        let open_cfg = LaunchConfig::try_parse_from([
            "comply-vr",
            "--skip-intake",
            "--no-media",
            "--binaural",
            "theta",
            "--designation",
            "UNIT 09",
        ])
        .unwrap();
        let mut open_app = build_startup_cli_test_app(open_cfg);
        open_app.update();
        open_app.update();
        assert_eq!(
            *open_app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );
        assert_eq!(
            *open_app.world().resource::<SessionMediaMode>(),
            SessionMediaMode::OpenEndedNoMedia
        );
        assert_eq!(
            open_app
                .world()
                .resource::<SessionDesignationConfig>()
                .designation
                .as_str(),
            "UNIT 09"
        );

        // 2. --skip-intake with existing --media -> emits LoadMediaCommand and boots into LockInSequence.
        let test_dir = std::env::temp_dir().join(format!(
            "comply_skip_intake_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&test_dir);
        let media_path = test_dir.join("track with spaces.mp3");
        std::fs::write(&media_path, b"audio").unwrap();
        let media_cfg = LaunchConfig::try_parse_from([
            "comply-vr",
            "--skip-intake",
            "--media",
            &media_path.to_string_lossy(),
        ])
        .unwrap();
        let mut media_app = build_startup_cli_test_app(media_cfg);
        media_app.update();
        media_app.update();
        assert_eq!(
            *media_app.world().resource::<State<SessionState>>().get(),
            SessionState::LockInSequence
        );
        assert_eq!(
            *media_app.world().resource::<SessionMediaMode>(),
            SessionMediaMode::AttachedMedia
        );

        // 3. --skip-intake with Tier 3 without --confirm-tier3 -> refuses skip and lands in IntakeLobby.
        let unconfirmed_t3 = LaunchConfig::try_parse_from([
            "comply-vr",
            "--skip-intake",
            "--no-media",
            "--safety-tier",
            "expanded",
        ])
        .unwrap();
        let mut t3_app = build_startup_cli_test_app(unconfirmed_t3);
        t3_app.update();
        t3_app.update();
        assert_eq!(
            *t3_app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
        assert!(
            t3_app
                .world()
                .resource::<IntakeConsentState>()
                .pending_boot_jump_to_sign_off
        );
        assert!(
            t3_app
                .world()
                .resource::<IntakeConsentState>()
                .pending_boot_notice
                .as_deref()
                .is_some_and(|m| m.contains("--confirm-tier3"))
        );

        // 4. --skip-intake with Painful without --confirm-painful -> refuses skip and lands in IntakeLobby.
        let unconfirmed_pain = LaunchConfig::try_parse_from([
            "comply-vr",
            "--skip-intake",
            "--no-media",
            "--gaze-punishment",
            "painful",
        ])
        .unwrap();
        let mut pain_app = build_startup_cli_test_app(unconfirmed_pain);
        pain_app.update();
        pain_app.update();
        assert_eq!(
            *pain_app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
        assert!(
            pain_app
                .world()
                .resource::<IntakeConsentState>()
                .pending_boot_notice
                .as_deref()
                .is_some_and(|m| m.contains("--confirm-painful"))
        );

        // 5. --skip-intake with missing --media file -> refuses skip and lands in IntakeLobby.
        let missing_media = LaunchConfig::try_parse_from([
            "comply-vr",
            "--skip-intake",
            "--media",
            &test_dir.join("missing_file.mp4").to_string_lossy(),
        ])
        .unwrap();
        let mut missing_app = build_startup_cli_test_app(missing_media);
        missing_app.update();
        missing_app.update();
        let _ = std::fs::remove_dir_all(&test_dir);
        assert_eq!(
            *missing_app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );
        assert!(
            missing_app
                .world()
                .resource::<IntakeConsentState>()
                .pending_boot_notice
                .as_deref()
                .is_some_and(|m| m.contains("not found"))
        );
    }
}
