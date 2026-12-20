use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bevy::ecs::resource::Resource;
use comply_director::MantraBankPreset;
use comply_dsp::{BinauralBeatPreset, NoiseBedMode};
use comply_media::{
    MantraTextStyle, VideoProjectionMode, VideoStereoLayout, detect_video_projection_from_path,
};
use comply_safety::{
    CognitiveOverloadMode, ConditioningMode, EndBehavior, ForcedFocusLockMode, FractionationMode,
    GazePunishmentIntifaceMode, GazePunishmentMode, IntifaceDriveMode, MindDrainMode,
    NodComplianceMode, PhotosensitivityTier, PostureMode, StereoDesktopMode, UnreliableRealityMode,
    VrMirrorFraming, VrMirrorMode, sanitize_session_designation,
};

/// Cross-platform clipboard target for copying Reception-configured CLI arguments (`FEAT-61`).
///
/// Uses an OS clipboard backend at runtime (`System`) and an injectable [`InMemory`](Self::InMemory)
/// sink in headless ECS tests so unit tests never touch the developer's host clipboard.
#[derive(Resource, Debug, Clone, Default)]
pub enum CliClipboardSink {
    #[default]
    System,
    InMemory(Arc<Mutex<Vec<String>>>),
}

impl CliClipboardSink {
    pub fn in_memory() -> (Self, Arc<Mutex<Vec<String>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (Self::InMemory(log.clone()), log)
    }

    pub fn write_text(&self, text: &str) -> Result<(), String> {
        match self {
            Self::InMemory(buf) => {
                let mut guard = buf
                    .lock()
                    .map_err(|_| "clipboard test buffer mutex poisoned".to_string())?;
                guard.push(text.to_string());
                Ok(())
            }
            Self::System => write_text_to_system_clipboard(text),
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn write_text_to_system_clipboard(text: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| "browser Window unavailable".to_string())?;
    let clipboard = window.navigator().clipboard();
    let _promise = clipboard.write_text(text);
    Ok(())
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn write_text_to_system_clipboard(text: &str) -> Result<(), String> {
    use core::ffi::c_void;

    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd_new_owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, h_mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h_mem: *mut c_void) -> i32;
        fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len().saturating_mul(std::mem::size_of::<u16>());

    // SAFETY: Standard Win32 clipboard ownership handoff for CF_UNICODETEXT HGLOBAL memory.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("Win32 OpenClipboard failed".to_string());
        }
        if EmptyClipboard() == 0 {
            let _ = CloseClipboard();
            return Err("Win32 EmptyClipboard failed".to_string());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            let _ = CloseClipboard();
            return Err("Win32 GlobalAlloc failed".to_string());
        }
        let locked = GlobalLock(hmem) as *mut u16;
        if locked.is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return Err("Win32 GlobalLock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), locked, utf16.len());
        let _ = GlobalUnlock(hmem);

        if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return Err("Win32 SetClipboardData failed".to_string());
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn write_text_to_system_clipboard(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to invoke pbcopy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("pbcopy write failed: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("pbcopy wait failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("pbcopy exited with {status}"))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn write_text_to_system_clipboard(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (bin, args) in candidates {
        let Ok(mut child) = Command::new(bin).args(*args).stdin(Stdio::piped()).spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take()
            && stdin.write_all(text.as_bytes()).is_err()
        {
            let _ = child.wait();
            continue;
        }
        if let Ok(status) = child.wait()
            && status.success()
        {
            return Ok(());
        }
    }
    Err("no supported clipboard utility (wl-copy, xclip, xsel) succeeded".to_string())
}

/// Read-only snapshot of all Reception-configurable session settings serialized for CLI relaunch.
///
/// Intentionally omits the RAM-only AVE Flashing Entrainment Headset unlock state so PSE waivers
/// are never persisted or bypassed via CLI flags (`FEAT-61`).
#[derive(Debug, Clone, PartialEq)]
pub struct CliExportSnapshot {
    pub is_desktop: bool,
    pub stereo_desktop_mode: StereoDesktopMode,
    pub swap_stereo_eyes: bool,
    pub vr_mirror_mode: VrMirrorMode,
    pub vr_mirror_framing: VrMirrorFraming,
    pub ipd_mm: f32,
    pub restraint_max_stretch_m: f32,
    pub armrest_half_width_m: f32,
    pub armrest_height_m: f32,
    pub armrest_forward_z_m: f32,
    pub selected_file: Option<PathBuf>,
    pub selected_is_video: bool,
    pub video_projection: VideoProjectionMode,
    pub video_stereo: VideoStereoLayout,
    pub environment: String,
    pub visualizer_mode: String,
    pub visualizer_palette: String,
    pub spiral_inward: bool,
    pub conditioning_mode: ConditioningMode,
    pub end_behavior: EndBehavior,
    pub posture: PostureMode,
    pub unreliable_reality: UnreliableRealityMode,
    pub focus_lock: ForcedFocusLockMode,
    pub mind_drain: MindDrainMode,
    pub fractionation: FractionationMode,
    pub nod_compliance: NodComplianceMode,
    pub cognitive_overload: CognitiveOverloadMode,
    pub gaze_punishment: GazePunishmentMode,
    pub pause_media_on_look_away: bool,
    pub gaze_punishment_intiface_mode: GazePunishmentIntifaceMode,
    pub chamber_hum_enabled: bool,
    pub noise_bed: NoiseBedMode,
    pub binaural_preset: BinauralBeatPreset,
    pub synth_gain: f32,
    pub mantra_preset: MantraBankPreset,
    pub mantra_style: MantraTextStyle,
    pub mic_breath_enabled: bool,
    pub intiface_enabled: bool,
    pub intiface_endpoint: String,
    pub intiface_drive_mode: IntifaceDriveMode,
    pub intiface_max_intensity: f32,
    pub elastic_restraint_haptics: bool,
    pub session_designation: Option<String>,
    pub photosensitivity_tier: PhotosensitivityTier,
    pub expanded_hypno_acknowledged: bool,
    pub painful_punishment_acknowledged: bool,
    pub photic_headset_active: bool,
}

impl Default for CliExportSnapshot {
    fn default() -> Self {
        Self {
            is_desktop: true,
            stereo_desktop_mode: StereoDesktopMode::Off,
            swap_stereo_eyes: false,
            vr_mirror_mode: VrMirrorMode::LeftEye,
            vr_mirror_framing: VrMirrorFraming::FillCrop,
            ipd_mm: 63.0,
            restraint_max_stretch_m: 0.35,
            armrest_half_width_m: comply_safety::DEFAULT_ARMREST_HALF_WIDTH_M,
            armrest_height_m: comply_safety::DEFAULT_ARMREST_HEIGHT_M,
            armrest_forward_z_m: comply_safety::DEFAULT_ARMREST_FORWARD_Z_M,
            selected_file: None,
            selected_is_video: false,
            video_projection: VideoProjectionMode::CurvedMonolith,
            video_stereo: VideoStereoLayout::Mono,
            environment: comply_director::ENV_CLINICAL_CHAMBER.to_string(),
            visualizer_mode: "logarithmic_spiral".to_string(),
            visualizer_palette: "clinical_cyan".to_string(),
            spiral_inward: true,
            conditioning_mode: ConditioningMode::ActiveResistance,
            end_behavior: EndBehavior::Aftercare,
            posture: PostureMode::Reclined,
            unreliable_reality: UnreliableRealityMode::Off,
            focus_lock: ForcedFocusLockMode::Off,
            mind_drain: MindDrainMode::Off,
            fractionation: FractionationMode::Off,
            nod_compliance: NodComplianceMode::Off,
            cognitive_overload: CognitiveOverloadMode::Off,
            gaze_punishment: GazePunishmentMode::Off,
            pause_media_on_look_away: false,
            gaze_punishment_intiface_mode: GazePunishmentIntifaceMode::PleasureDenial,
            chamber_hum_enabled: true,
            noise_bed: NoiseBedMode::Off,
            binaural_preset: BinauralBeatPreset::Off,
            synth_gain: 0.20,
            mantra_preset: MantraBankPreset::Off,
            mantra_style: MantraTextStyle::SoftDrift,
            mic_breath_enabled: false,
            intiface_enabled: false,
            intiface_endpoint: comply_safety::DEFAULT_INTIFACE_ENDPOINT.to_string(),
            intiface_drive_mode: IntifaceDriveMode::AudioAndBreath,
            intiface_max_intensity: 0.75,
            elastic_restraint_haptics: true,
            session_designation: None,
            photosensitivity_tier: PhotosensitivityTier::StrictSafe,
            expanded_hypno_acknowledged: false,
            painful_punishment_acknowledged: false,
            photic_headset_active: false,
        }
    }
}

/// Result of serializing a Reception session configuration for direct CLI / URL relaunch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliExportResult {
    pub tokens: Vec<String>,
    pub args_string: String,
    pub query_string: String,
    pub included_skip_intake: bool,
    pub excluded_ram_only_photic: bool,
    pub missing_consent_gates: Vec<&'static str>,
}

/// Quotes a single CLI argument safely when it contains whitespace or shell metacharacters.
pub fn shell_quote_arg(arg: &str) -> String {
    let safe_unquoted = !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'/' | b':' | b'\\' | b'=' | b',' | b'+' | b'@'
                )
        });
    if safe_unquoted {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut trailing_slashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            trailing_slashes += 1;
            out.push('\\');
        } else if ch == '"' {
            for _ in 0..trailing_slashes {
                out.push('\\');
            }
            trailing_slashes = 0;
            out.push_str("\\\"");
        } else {
            trailing_slashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..trailing_slashes {
        out.push('\\');
    }
    out.push('"');
    out
}

fn percent_encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

fn format_float_trim(value: f32, decimals: usize) -> String {
    let raw = format!("{value:.decimals$}");
    if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        raw
    }
}

fn mantra_bank_slug(preset: MantraBankPreset) -> &'static str {
    match preset {
        MantraBankPreset::Off => "off",
        MantraBankPreset::DeepFocus => "deep_focus",
        MantraBankPreset::CalmSurrender => "calm_surrender",
        MantraBankPreset::SleepDrift => "sleep_drift",
        MantraBankPreset::PinkDrift => "pink_drift",
        MantraBankPreset::DroneProtocol => "drone_protocol",
        MantraBankPreset::GoodPet => "good_pet",
        MantraBankPreset::SpaMelt => "spa_melt",
    }
}

fn intiface_drive_slug(mode: IntifaceDriveMode) -> &'static str {
    match mode {
        IntifaceDriveMode::AudioAndBreath => "audio_breath",
        IntifaceDriveMode::SubBassEnvelope => "sub_bass",
        IntifaceDriveMode::BreathingWave => "breathing_wave",
        IntifaceDriveMode::SidecarOnly => "sidecar_only",
    }
}

fn video_projection_slug(mode: VideoProjectionMode) -> &'static str {
    match mode {
        VideoProjectionMode::Flat => "flat",
        VideoProjectionMode::CurvedMonolith => "curved",
        VideoProjectionMode::OpticalVisor => "visor",
        VideoProjectionMode::Dome180 => "vr180",
        VideoProjectionMode::Dome360 => "vr360",
    }
}

fn video_stereo_slug(layout: VideoStereoLayout) -> &'static str {
    match layout {
        VideoStereoLayout::Mono => "mono",
        VideoStereoLayout::SideBySide => "sbs",
        VideoStereoLayout::TopBottom => "tb",
    }
}

/// Formats active/non-default Reception configuration into deterministic shell-safe CLI tokens
/// and Web URL query parameters (`FEAT-61`).
pub fn format_session_cli_args(snap: &CliExportSnapshot) -> CliExportResult {
    let mut missing_consent_gates = Vec::new();
    if snap.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno
        && !snap.expanded_hypno_acknowledged
    {
        missing_consent_gates.push("Tier 3 Expanded Hypno");
    }
    if snap.gaze_punishment == GazePunishmentMode::Painful && !snap.painful_punishment_acknowledged
    {
        missing_consent_gates.push("Painful Look-Away Mode");
    }
    let included_skip_intake = missing_consent_gates.is_empty();
    let excluded_ram_only_photic = snap.photic_headset_active;

    let mut tokens: Vec<String> = Vec::new();
    let mut query_pairs: Vec<(String, String)> = Vec::new();

    let push_flag =
        |tokens: &mut Vec<String>, query: &mut Vec<(String, String)>, flag: &str, qkey: &str| {
            tokens.push(flag.to_string());
            query.push((qkey.to_string(), "1".to_string()));
        };
    let push_kv = |tokens: &mut Vec<String>,
                   query: &mut Vec<(String, String)>,
                   flag: &str,
                   qkey: &str,
                   val: String| {
        tokens.push(flag.to_string());
        tokens.push(val.clone());
        query.push((qkey.to_string(), val));
    };

    if included_skip_intake {
        push_flag(
            &mut tokens,
            &mut query_pairs,
            "--skip-intake",
            "skip_intake",
        );
    }

    match snap.stereo_desktop_mode {
        StereoDesktopMode::Off => {
            if snap.is_desktop {
                tokens.push("--desktop".to_string());
            }
        }
        StereoDesktopMode::FullSbs => {
            push_flag(&mut tokens, &mut query_pairs, "--sbs", "sbs");
        }
        StereoDesktopMode::HalfSbs => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--stereo-desktop",
                "stereo_desktop",
                "half-sbs".to_string(),
            );
        }
        StereoDesktopMode::TopBottom => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--stereo-desktop",
                "stereo_desktop",
                "top-bottom".to_string(),
            );
        }
    }

    if snap.swap_stereo_eyes {
        push_flag(&mut tokens, &mut query_pairs, "--swap-eyes", "swap_eyes");
    }

    if !snap.is_desktop {
        match snap.vr_mirror_mode {
            VrMirrorMode::LeftEye => {}
            VrMirrorMode::RightEye => {
                tokens.push("--vr-mirror".to_string());
                tokens.push("right".to_string());
            }
            VrMirrorMode::StereoBoth => {
                tokens.push("--vr-mirror".to_string());
                tokens.push("stereo".to_string());
            }
            VrMirrorMode::Off => {
                tokens.push("--no-vr-mirror".to_string());
            }
        }
        if snap.vr_mirror_framing == VrMirrorFraming::FitFullEye
            && snap.vr_mirror_mode != VrMirrorMode::Off
        {
            tokens.push("--vr-mirror-framing".to_string());
            tokens.push("fit".to_string());
        }
    }

    if (snap.ipd_mm - 63.0).abs() > 0.05 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--ipd-mm",
            "ipd_mm",
            format_float_trim(snap.ipd_mm, 1),
        );
    }
    if (snap.restraint_max_stretch_m - 0.35).abs() > 0.005 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--restraint-stretch-m",
            "restraint_stretch_m",
            format_float_trim(snap.restraint_max_stretch_m, 2),
        );
    }
    if (snap.armrest_half_width_m - comply_safety::DEFAULT_ARMREST_HALF_WIDTH_M).abs() > 0.005 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--armrest-half-width",
            "armrest_half_width",
            format_float_trim(snap.armrest_half_width_m, 2),
        );
    }
    if (snap.armrest_height_m - comply_safety::DEFAULT_ARMREST_HEIGHT_M).abs() > 0.005 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--armrest-height",
            "armrest_height",
            format_float_trim(snap.armrest_height_m, 3),
        );
    }
    if (snap.armrest_forward_z_m - comply_safety::DEFAULT_ARMREST_FORWARD_Z_M).abs() > 0.005 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--armrest-depth",
            "armrest_depth",
            format_float_trim(snap.armrest_forward_z_m, 2),
        );
    }

    if let Some(path) = snap.selected_file.as_ref() {
        tokens.push("--media".to_string());
        tokens.push(path.to_string_lossy().into_owned());
        if snap.selected_is_video {
            let detected = detect_video_projection_from_path(path);
            if snap.video_projection != detected.projection {
                push_kv(
                    &mut tokens,
                    &mut query_pairs,
                    "--video-projection",
                    "video_projection",
                    video_projection_slug(snap.video_projection).to_string(),
                );
            }
            if snap.video_stereo != detected.stereo {
                push_kv(
                    &mut tokens,
                    &mut query_pairs,
                    "--video-stereo",
                    "video_stereo",
                    video_stereo_slug(snap.video_stereo).to_string(),
                );
            }
        }
    } else {
        push_flag(&mut tokens, &mut query_pairs, "--no-media", "no_media");
    }

    if snap.environment != comply_director::ENV_CLINICAL_CHAMBER {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--env",
            "env",
            snap.environment.clone(),
        );
    }
    if snap.visualizer_mode != "logarithmic_spiral" {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--visualizer",
            "visualizer",
            snap.visualizer_mode.clone(),
        );
    }
    if snap.visualizer_palette != "clinical_cyan" {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--palette",
            "palette",
            snap.visualizer_palette.clone(),
        );
    }
    if !snap.spiral_inward {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--spiral-direction",
            "spiral_direction",
            "outward".to_string(),
        );
    }
    if snap.conditioning_mode == ConditioningMode::PassiveSurrender {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--mode",
            "mode",
            "passive".to_string(),
        );
    }
    if snap.end_behavior == EndBehavior::SleepFade {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--end-behavior",
            "end_behavior",
            "sleep-fade".to_string(),
        );
    }
    if snap.posture == PostureMode::Upright {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--posture",
            "posture",
            "upright".to_string(),
        );
    }

    match snap.unreliable_reality {
        UnreliableRealityMode::Off => {}
        UnreliableRealityMode::Subtle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--reality-drift",
                "reality_drift",
                "subtle".to_string(),
            );
        }
        UnreliableRealityMode::Playful => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--reality-drift",
                "reality_drift",
                "playful".to_string(),
            );
        }
    }
    match snap.focus_lock {
        ForcedFocusLockMode::Off => {}
        ForcedFocusLockMode::Gentle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--focus-lock",
                "focus_lock",
                "gentle".to_string(),
            );
        }
        ForcedFocusLockMode::Strict => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--focus-lock",
                "focus_lock",
                "strict".to_string(),
            );
        }
    }
    match snap.mind_drain {
        MindDrainMode::Off => {}
        MindDrainMode::Subtle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--mind-drain",
                "mind_drain",
                "subtle".to_string(),
            );
        }
        MindDrainMode::Intense => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--mind-drain",
                "mind_drain",
                "intense".to_string(),
            );
        }
    }
    match snap.fractionation {
        FractionationMode::Off => {}
        FractionationMode::Gentle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--fractionation",
                "fractionation",
                "gentle".to_string(),
            );
        }
        FractionationMode::Intense => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--fractionation",
                "fractionation",
                "intense".to_string(),
            );
        }
    }
    match snap.nod_compliance {
        NodComplianceMode::Off => {}
        NodComplianceMode::Gentle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--nod-prompts",
                "nod_prompts",
                "gentle".to_string(),
            );
        }
        NodComplianceMode::Strict => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--nod-prompts",
                "nod_prompts",
                "strict".to_string(),
            );
        }
    }
    match snap.cognitive_overload {
        CognitiveOverloadMode::Off => {}
        CognitiveOverloadMode::Subtle => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--cognitive-overload",
                "cognitive_overload",
                "subtle".to_string(),
            );
        }
        CognitiveOverloadMode::Intense => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--cognitive-overload",
                "cognitive_overload",
                "intense".to_string(),
            );
        }
    }
    match snap.gaze_punishment {
        GazePunishmentMode::Off => {}
        GazePunishmentMode::Mild => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--gaze-punishment",
                "gaze_punishment",
                "mild".to_string(),
            );
        }
        GazePunishmentMode::Strict => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--gaze-punishment",
                "gaze_punishment",
                "strict".to_string(),
            );
        }
        GazePunishmentMode::Painful => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--gaze-punishment",
                "gaze_punishment",
                "painful".to_string(),
            );
        }
    }
    if snap.pause_media_on_look_away {
        push_flag(
            &mut tokens,
            &mut query_pairs,
            "--pause-on-look-away",
            "pause_on_look_away",
        );
    }
    if snap.gaze_punishment_intiface_mode == GazePunishmentIntifaceMode::AversivePulse {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--gaze-punishment-intiface",
            "gaze_punishment_intiface",
            "pulse".to_string(),
        );
    }

    if !snap.chamber_hum_enabled {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--chamber-hum",
            "chamber_hum",
            "off".to_string(),
        );
    }
    match snap.noise_bed {
        NoiseBedMode::Off => {}
        NoiseBedMode::Pink => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--noise-bed",
                "noise_bed",
                "pink".to_string(),
            );
        }
        NoiseBedMode::Brown => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--noise-bed",
                "noise_bed",
                "brown".to_string(),
            );
        }
    }
    match snap.binaural_preset {
        BinauralBeatPreset::Off => {}
        BinauralBeatPreset::Alpha10Hz => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--binaural",
                "binaural",
                "alpha".to_string(),
            );
        }
        BinauralBeatPreset::Theta5_5Hz => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--binaural",
                "binaural",
                "theta".to_string(),
            );
        }
    }
    if (snap.synth_gain - 0.20).abs() > 0.01 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--synth-gain",
            "synth_gain",
            format_float_trim(snap.synth_gain.clamp(0.0, 1.0), 2),
        );
    }
    if snap.mantra_preset != MantraBankPreset::Off {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--mantra-bank",
            "mantra_bank",
            mantra_bank_slug(snap.mantra_preset).to_string(),
        );
    }
    match snap.mantra_style {
        MantraTextStyle::SoftDrift => {}
        MantraTextStyle::Teleprompter => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--mantra-style",
                "mantra_style",
                "teleprompter".to_string(),
            );
        }
        MantraTextStyle::RhythmicPulse => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--mantra-style",
                "mantra_style",
                "pulse".to_string(),
            );
        }
    }
    if snap.mic_breath_enabled {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--mic-breath",
            "mic_breath",
            "on".to_string(),
        );
    }
    if snap.intiface_enabled {
        push_flag(&mut tokens, &mut query_pairs, "--intiface", "intiface");
    }
    if snap.intiface_endpoint.trim() != comply_safety::DEFAULT_INTIFACE_ENDPOINT
        && !snap.intiface_endpoint.trim().is_empty()
    {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--intiface-url",
            "intiface_url",
            snap.intiface_endpoint.trim().to_string(),
        );
    }
    if snap.intiface_drive_mode != IntifaceDriveMode::AudioAndBreath {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--intiface-drive",
            "intiface_drive",
            intiface_drive_slug(snap.intiface_drive_mode).to_string(),
        );
    }
    if (snap.intiface_max_intensity - 0.75).abs() > 0.01 {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--intiface-cap",
            "intiface_cap",
            format_float_trim(snap.intiface_max_intensity.clamp(0.05, 1.0), 2),
        );
    }
    if !snap.elastic_restraint_haptics {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--elastic-haptics",
            "elastic_haptics",
            "off".to_string(),
        );
    }
    if let Some(clean_desig) = snap
        .session_designation
        .as_deref()
        .map(sanitize_session_designation)
        .filter(|s| !s.is_empty())
    {
        push_kv(
            &mut tokens,
            &mut query_pairs,
            "--designation",
            "designation",
            clean_desig,
        );
    }

    match snap.photosensitivity_tier {
        PhotosensitivityTier::StrictSafe => {}
        PhotosensitivityTier::GentleEntrainment => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--safety-tier",
                "safety_tier",
                "gentle".to_string(),
            );
        }
        PhotosensitivityTier::ExpandedHypno => {
            push_kv(
                &mut tokens,
                &mut query_pairs,
                "--safety-tier",
                "safety_tier",
                "expanded".to_string(),
            );
        }
    }
    if snap.photosensitivity_tier == PhotosensitivityTier::ExpandedHypno
        && snap.expanded_hypno_acknowledged
    {
        push_flag(
            &mut tokens,
            &mut query_pairs,
            "--confirm-tier3",
            "confirm_tier3",
        );
    }
    if snap.gaze_punishment == GazePunishmentMode::Painful && snap.painful_punishment_acknowledged {
        push_flag(
            &mut tokens,
            &mut query_pairs,
            "--confirm-painful",
            "confirm_painful",
        );
    }

    let args_string = tokens
        .iter()
        .map(|tok| shell_quote_arg(tok))
        .collect::<Vec<_>>()
        .join(" ");

    let query_string = if query_pairs.is_empty() {
        String::new()
    } else {
        let encoded: Vec<String> = query_pairs
            .iter()
            .map(|(k, v)| format!("{k}={}", percent_encode_query_component(v)))
            .collect();
        format!("?{}", encoded.join("&"))
    };

    CliExportResult {
        tokens,
        args_string,
        query_string,
        included_skip_intake,
        excluded_ram_only_photic,
        missing_consent_gates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_snapshot_stays_concise_and_omits_ram_only_photic_unlock() {
        let snap = CliExportSnapshot {
            photic_headset_active: true,
            ..Default::default()
        };
        let res = format_session_cli_args(&snap);
        assert!(res.included_skip_intake);
        assert!(res.excluded_ram_only_photic);
        assert!(res.missing_consent_gates.is_empty());
        assert_eq!(res.args_string, "--skip-intake --desktop --no-media");
        assert!(!res.args_string.contains("photic"));
        assert!(!res.args_string.contains("visor"));
    }

    #[test]
    fn quotes_spaces_and_withholds_skip_intake_when_consent_gates_unchecked() {
        let snap = CliExportSnapshot {
            selected_file: Some(PathBuf::from(r"D:\My Media\Hypno Loop (VR180)_SBS.mp4")),
            selected_is_video: true,
            video_projection: VideoProjectionMode::Dome180,
            video_stereo: VideoStereoLayout::SideBySide,
            photosensitivity_tier: PhotosensitivityTier::ExpandedHypno,
            expanded_hypno_acknowledged: false,
            gaze_punishment: GazePunishmentMode::Painful,
            painful_punishment_acknowledged: false,
            session_designation: Some("UNIT 42".to_string()),
            ..Default::default()
        };
        let res = format_session_cli_args(&snap);
        assert!(!res.included_skip_intake);
        assert_eq!(res.missing_consent_gates.len(), 2);
        assert!(!res.args_string.contains("--skip-intake"));
        assert!(!res.args_string.contains("--confirm-tier3"));
        assert!(!res.args_string.contains("--confirm-painful"));
        assert!(
            res.args_string
                .contains(r#""D:\My Media\Hypno Loop (VR180)_SBS.mp4""#)
        );
        assert!(res.args_string.contains(r#""UNIT 42""#));
    }

    #[test]
    fn in_memory_clipboard_sink_captures_written_payload() {
        let (sink, log) = CliClipboardSink::in_memory();
        sink.write_text("--skip-intake --desktop --no-media")
            .expect("write");
        let entries = log.lock().unwrap();
        assert_eq!(entries.as_slice(), &["--skip-intake --desktop --no-media"]);
    }
}
