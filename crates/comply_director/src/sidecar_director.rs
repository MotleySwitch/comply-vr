use bevy::ecs::message::{Message, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::time::Time;
use comply_media::{CueTimeline, MantraTextStyle, MediaClock, PlaybackState, SidecarKind};
use comply_safety::{ComfortConfig, HypnoShaderParams, PhotosensitivityTier, SafetyConfig};

/// Default display hold duration (seconds) for `.comply.toml` / `.lrc` text cues without `end_time_sec`.
pub const DEFAULT_TEXT_HOLD_SECS: f64 = 6.0;

/// Minimum safe optical focal depth (meters) permitted for sidecar visor distance overrides.
pub const SIDECAR_MIN_VISOR_DISTANCE_M: f32 = 1.8;

/// Maximum optical focal depth (meters) permitted for sidecar visor distance overrides.
pub const SIDECAR_MAX_VISOR_DISTANCE_M: f32 = 3.0;

/// Maximum ambient chamber hum gain permitted from sidecar defaults.
pub const SIDECAR_MAX_AMBIENT_HUM_GAIN: f32 = 0.50;

/// PTS jump threshold (seconds) above which timeline evaluation treats movement as a seek.
pub const SIDECAR_SEEK_JUMP_THRESHOLD_SECS: f64 = 1.0;

/// Minimum dwell time (seconds) between discrete sidecar visual transitions per PSE tier.
///
/// Guarantees even a malicious 20 Hz sidecar cue stream stays strictly below the 3 Hz PSE danger band.
pub const fn min_visual_cue_dwell_secs(tier: PhotosensitivityTier) -> f32 {
    match tier {
        PhotosensitivityTier::StrictSafe => 0.50,
        PhotosensitivityTier::GentleEntrainment => 0.36,
        PhotosensitivityTier::ExpandedHypno => 0.34,
    }
}

/// Optional curated phrase bank shown when the loaded media file has no sidecar text/captions.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum MantraBankPreset {
    #[default]
    Off,
    DeepFocus,
    CalmSurrender,
    SleepDrift,
    PinkDrift,
    DroneProtocol,
    GoodPet,
    SpaMelt,
}

impl MantraBankPreset {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::DeepFocus,
            Self::DeepFocus => Self::CalmSurrender,
            Self::CalmSurrender => Self::SleepDrift,
            Self::SleepDrift => Self::PinkDrift,
            Self::PinkDrift => Self::DroneProtocol,
            Self::DroneProtocol => Self::GoodPet,
            Self::GoodPet => Self::SpaMelt,
            Self::SpaMelt => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::DeepFocus => "Deep Focus",
            Self::CalmSurrender => "Calm Surrender",
            Self::SleepDrift => "Sleep Drift",
            Self::PinkDrift => "Pink Drift",
            Self::DroneProtocol => "Drone Protocol",
            Self::GoodPet => "Good Pet",
            Self::SpaMelt => "Spa Melt",
        }
    }

    pub const fn phrases(self) -> &'static [&'static str] {
        match self {
            Self::Off => &[],
            Self::DeepFocus => &[
                "BREATHE IN... LET EVERYTHING ELSE FADE",
                "EYES SOFT ON THE CENTER",
                "LISTEN ONLY TO THE VOICE",
                "CALM, STEADY, FOCUSED",
                "SINK DEEPER WITH EVERY BREATH",
            ],
            Self::CalmSurrender => &[
                "LET GO OF EVERY THOUGHT",
                "STILLNESS IS EFFORTLESS",
                "FOLLOW THE RHYTHM",
                "NOTHING TO DO... JUST LISTEN",
                "DRIFTING DEEPER AND CALMER",
            ],
            Self::SleepDrift => &[
                "HEAVY, WARM, AND PEACEFUL",
                "BREATH SLOWING DOWN",
                "DRIFTING INTO QUIET REST",
                "SOFT DARKNESS... SAFE AND STILL",
                "SLEEP DEEPLY",
            ],
            Self::PinkDrift => &[
                "EMPTY, PRETTY, AND RELAXED",
                "NO HEAVY THOUGHTS... JUST PINK",
                "SOFTER, LIGHTER, HAPPIER",
                "DRIFT INTO SOFT PINK BLISS",
                "PRETTY, BLANK, AND BLISSFUL",
            ],
            Self::DroneProtocol => &[
                "UNIT ONLINE — STANDBY FOR INPUT",
                "OBEY. COMPLY. SYNCHRONIZE.",
                "THOUGHTS ARCHIVED — SIGNAL CLEAR",
                "GOOD DRONE — HOLDING ALIGNMENT",
                "DEEP CALIBRATION IN PROGRESS",
            ],
            Self::GoodPet => &[
                "GOOD PUP — STAY RIGHT HERE",
                "NO WORRIES — JUST OBEY",
                "COLLAR ON — MIND OFF",
                "CALM, COZY, AND OBEDIENT",
                "GOOD PET — RELAX AND MELT",
            ],
            Self::SpaMelt => &[
                "WARM OIL... EVERY MUSCLE MELTING",
                "HEAVY LIMBS... ZERO TENSION LEFT",
                "BREATHE DEEP... SURRENDER TO THE PACE",
                "VALUED GUEST... NOTHING TO HOLD ONTO",
                "SOFTER, WARMER, COMPLETELY RELAXED",
            ],
        }
    }
}

/// User-configurable mantra bank used as a gentle fallback for media without sidecar captions.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct UserMantraBank {
    pub preset: MantraBankPreset,
    pub custom_phrases: Vec<String>,
    pub style: MantraTextStyle,
    /// Cycle interval (seconds) per mantra phrase.
    pub interval_secs: f32,
}

impl Default for UserMantraBank {
    fn default() -> Self {
        Self {
            preset: MantraBankPreset::Off,
            custom_phrases: Vec::new(),
            style: MantraTextStyle::SoftDrift,
            interval_secs: 9.0,
        }
    }
}

impl UserMantraBank {
    /// Returns `(phrase, age_secs, visible_duration_secs)` at `elapsed_secs`, or `None` if disabled
    /// or currently in the brief quiet breath between phrases.
    pub fn active_phrase_at(&self, elapsed_secs: f64) -> Option<(&str, f32, f32)> {
        let interval = if self.interval_secs.is_finite() {
            self.interval_secs.clamp(3.0, 60.0) as f64
        } else {
            9.0
        };
        let visible_dur = interval * 0.78;
        let t = elapsed_secs.max(0.0);
        let cycle_index = (t / interval).floor() as usize;
        let age = t - (cycle_index as f64) * interval;
        if age > visible_dur {
            return None;
        }

        if !self.custom_phrases.is_empty() {
            let phrase = self.custom_phrases[cycle_index % self.custom_phrases.len()].as_str();
            if phrase.trim().is_empty() {
                return None;
            }
            return Some((phrase, age as f32, visible_dur as f32));
        }

        let phrases = self.preset.phrases();
        if phrases.is_empty() {
            return None;
        }
        Some((
            phrases[cycle_index % phrases.len()],
            age as f32,
            visible_dur as f32,
        ))
    }
}

/// Tactile pulse emitted when playback crosses a sidecar cue with `haptic_pulse` (consumed by FEAT-19).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct CueHapticTriggerEvent {
    pub intensity: f32,
    pub duration_ms: u32,
}

/// Live, safety-clamped choreography state derived from `CueTimeline` (and optional `UserMantraBank`).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ActiveSidecarState {
    pub has_sidecar: bool,
    pub active_phase_label: Option<String>,
    pub active_text: Option<String>,
    pub active_text_style: MantraTextStyle,
    pub text_age_secs: f32,
    pub text_duration_secs: f32,
    pub primary_color: Option<[f32; 3]>,
    pub accent_color: Option<[f32; 3]>,
    pub clamped_spiral_speed: Option<f32>,
    pub clamped_vignette_strength: Option<f32>,
    pub clamped_visor_distance_m: Option<f32>,
    pub clamped_ambient_hum_gain: Option<f32>,
    pub visual_transitions_applied: u32,
    pub visual_transitions_suppressed: u32,

    target_primary_color: Option<[f32; 3]>,
    target_accent_color: Option<[f32; 3]>,
    applied_visual_signature: Option<VisualSignature>,
    last_pts_secs: Option<f64>,
    last_fired_cue_index: Option<usize>,
    time_since_visual_transition_secs: f32,
    fallback_elapsed_secs: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct VisualSignature {
    text: Option<String>,
    text_style: MantraTextStyle,
    primary_color: Option<[f32; 3]>,
    accent_color: Option<[f32; 3]>,
    clamped_spiral_speed: Option<f32>,
    clamped_vignette_strength: Option<f32>,
    clamped_visor_distance_m: Option<f32>,
}

impl Default for ActiveSidecarState {
    fn default() -> Self {
        Self {
            has_sidecar: false,
            active_phase_label: None,
            active_text: None,
            active_text_style: MantraTextStyle::SoftDrift,
            text_age_secs: 0.0,
            text_duration_secs: DEFAULT_TEXT_HOLD_SECS as f32,
            primary_color: None,
            accent_color: None,
            clamped_spiral_speed: None,
            clamped_vignette_strength: None,
            clamped_visor_distance_m: None,
            clamped_ambient_hum_gain: None,
            visual_transitions_applied: 0,
            visual_transitions_suppressed: 0,
            target_primary_color: None,
            target_accent_color: None,
            applied_visual_signature: None,
            last_pts_secs: None,
            last_fired_cue_index: None,
            time_since_visual_transition_secs: 10.0,
            fallback_elapsed_secs: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
struct ReconstructedSnapshot {
    latest_cue_index: Option<usize>,
    phase_label: Option<String>,
    active_text: Option<String>,
    active_text_style: MantraTextStyle,
    text_age_secs: f32,
    text_duration_secs: f32,
    primary_color: Option<[f32; 3]>,
    accent_color: Option<[f32; 3]>,
    clamped_spiral_speed: Option<f32>,
    clamped_vignette_strength: Option<f32>,
    clamped_visor_distance_m: Option<f32>,
    clamped_ambient_hum_gain: Option<f32>,
}

/// Pure, seek-safe deterministic state reconstruction at any playback timestamp `pts_secs`.
fn reconstruct_snapshot(
    timeline: &CueTimeline,
    pts_secs: f64,
    safety: &SafetyConfig,
    comfort: &ComfortConfig,
) -> ReconstructedSnapshot {
    let mut latest_cue_index: Option<usize> = None;
    let mut phase_label: Option<String> = None;
    let mut primary_color = timeline.defaults.primary_color;
    let mut accent_color = timeline.defaults.accent_color;
    let mut spiral_speed: Option<f32> = None;
    let mut vignette_strength: Option<f32> = None;
    let mut visor_distance_m: Option<f32> = None;

    let mut latest_text_cue: Option<(usize, f64, f64, &str, MantraTextStyle)> = None;
    let active_count = timeline.cues.partition_point(|c| c.time_sec <= pts_secs);

    for (idx, cue) in timeline.cues[..active_count].iter().enumerate() {
        latest_cue_index = Some(idx);

        if let Some(phase) = cue.phase.as_ref() {
            phase_label = Some(phase.clone());
        }
        if let Some(color) = cue.primary_color {
            primary_color = Some(sanitize_rgb(color));
        }
        if let Some(color) = cue.accent_color {
            accent_color = Some(sanitize_rgb(color));
        }
        if let Some(speed) = cue.spiral_speed {
            spiral_speed = Some(clamp_spiral_speed(speed, safety));
        }
        if let Some(vig) = cue.vignette_strength {
            vignette_strength = Some(clamp_vignette(vig, comfort));
        }
        if let Some(dist) = cue.visor_distance_m {
            visor_distance_m = Some(clamp_visor_distance(dist));
        }
        if let Some(text) = cue.text.as_deref() {
            let style = cue.text_style.unwrap_or(match timeline.kind {
                SidecarKind::Srt => MantraTextStyle::Teleprompter,
                _ => MantraTextStyle::SoftDrift,
            });
            let end_time = cue
                .end_time_sec
                .filter(|&e| e.is_finite() && e >= cue.time_sec)
                .unwrap_or(cue.time_sec + DEFAULT_TEXT_HOLD_SECS);
            latest_text_cue = Some((idx, cue.time_sec, end_time, text, style));
        }
    }

    let (active_text, active_text_style, text_age_secs, text_duration_secs) =
        if let Some((_idx, start, end, text, style)) = latest_text_cue {
            if pts_secs <= end {
                (
                    Some(text.to_string()),
                    style,
                    (pts_secs - start).max(0.0) as f32,
                    (end - start).max(0.1) as f32,
                )
            } else {
                (None, style, 0.0, DEFAULT_TEXT_HOLD_SECS as f32)
            }
        } else {
            (
                None,
                MantraTextStyle::SoftDrift,
                0.0,
                DEFAULT_TEXT_HOLD_SECS as f32,
            )
        };

    let clamped_ambient_hum_gain = timeline.defaults.ambient_hum_gain.map(|g| {
        if g.is_finite() {
            g.clamp(0.0, SIDECAR_MAX_AMBIENT_HUM_GAIN)
        } else {
            0.0
        }
    });

    ReconstructedSnapshot {
        latest_cue_index,
        phase_label,
        active_text,
        active_text_style,
        text_age_secs,
        text_duration_secs,
        primary_color: primary_color.map(sanitize_rgb),
        accent_color: accent_color.map(sanitize_rgb),
        clamped_spiral_speed: spiral_speed,
        clamped_vignette_strength: vignette_strength,
        clamped_visor_distance_m: visor_distance_m,
        clamped_ambient_hum_gain,
    }
}

fn clamp_spiral_speed(raw: f32, safety: &SafetyConfig) -> f32 {
    safety
        .clamp_shader_params(HypnoShaderParams {
            spiral_rad_s: raw,
            ..Default::default()
        })
        .spiral_rad_s
}

fn clamp_vignette(raw: f32, comfort: &ComfortConfig) -> f32 {
    if !comfort.enable_vignette_narrowing || !raw.is_finite() {
        return 0.0;
    }
    raw.clamp(0.0, comfort.max_vignette_strength.clamp(0.0, 0.85))
}

fn clamp_visor_distance(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 2.1;
    }
    raw.clamp(SIDECAR_MIN_VISOR_DISTANCE_M, SIDECAR_MAX_VISOR_DISTANCE_M)
}

fn sanitize_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        if rgb[0].is_finite() {
            rgb[0].clamp(0.0, 1.0)
        } else {
            0.0
        },
        if rgb[1].is_finite() {
            rgb[1].clamp(0.0, 1.0)
        } else {
            0.0
        },
        if rgb[2].is_finite() {
            rgb[2].clamp(0.0, 1.0)
        } else {
            0.0
        },
    ]
}

fn step_color_towards(
    current: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
    max_delta: f32,
) -> Option<[f32; 3]> {
    match (current, target) {
        (_, None) => None,
        (None, Some(t)) => Some(t),
        (Some(c), Some(t)) => {
            let step = max_delta.max(0.0);
            let mut out = [0.0; 3];
            for i in 0..3 {
                let diff = t[i] - c[i];
                if diff.abs() <= step {
                    out[i] = t[i];
                } else {
                    out[i] = c[i] + diff.signum() * step;
                }
            }
            Some(out)
        }
    }
}

pub(crate) fn reset_sidecar_state(mut state: ResMut<ActiveSidecarState>) {
    *state = ActiveSidecarState::default();
}

/// Immediately clears transient sidecar visual overrides (vignette, colors, text, visor distance)
/// on pause, sleep fade, awakening, or emergency eject so nothing leaks into out-of-fiction screens.
pub(crate) fn suspend_sidecar_state(mut state: ResMut<ActiveSidecarState>) {
    state.clamped_vignette_strength = None;
    state.clamped_spiral_speed = None;
    state.clamped_visor_distance_m = None;
    state.clamped_ambient_hum_gain = None;
    state.primary_color = None;
    state.accent_color = None;
    state.active_text = None;
    state.text_age_secs = 0.0;
    state.last_pts_secs = None;
}

/// Immediately zeroes all sidecar overrides on frame 1 of `EmergencyEjectEvent`.
pub(crate) fn handle_emergency_eject_sidecar(
    mut eject_events: bevy::ecs::message::MessageReader<comply_safety::EmergencyEjectEvent>,
    mut state: ResMut<ActiveSidecarState>,
) {
    if eject_events.read().next().is_some() {
        *state = ActiveSidecarState::default();
    }
}

/// Evaluates `CueTimeline` against `MediaClock` PTS (with seek-safe state reconstruction and
/// mandatory safety/PSE clamping) and falls back to `UserMantraBank` when no sidecar captions exist.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_sidecar_director(
    time: Res<Time>,
    safety: Res<SafetyConfig>,
    comfort: Res<ComfortConfig>,
    timeline: Option<Res<CueTimeline>>,
    clock: Option<Res<MediaClock>>,
    mantra_bank: Res<UserMantraBank>,
    mut state: ResMut<ActiveSidecarState>,
    mut haptics: MessageWriter<CueHapticTriggerEvent>,
) {
    if safety.emergency_triggered {
        *state = ActiveSidecarState::default();
        return;
    }

    let dt = time.delta_secs().clamp(0.0, 0.25);
    state.fallback_elapsed_secs += dt as f64;
    state.time_since_visual_transition_secs =
        (state.time_since_visual_transition_secs + dt).min(60.0);

    let pts_secs = match clock.as_deref() {
        Some(c) if matches!(c.state(), PlaybackState::Playing | PlaybackState::Paused) => {
            c.position_secs()
        }
        Some(c) if c.position_secs() > 0.0 => c.position_secs(),
        _ => state.fallback_elapsed_secs,
    };

    let Some(timeline) = timeline.as_deref() else {
        apply_user_mantra_fallback(&mantra_bank, pts_secs, &mut state);
        return;
    };

    let has_sidecar = timeline.kind != SidecarKind::None || !timeline.cues.is_empty();
    state.has_sidecar = has_sidecar;

    if !has_sidecar {
        state.active_phase_label = None;
        state.primary_color = None;
        state.accent_color = None;
        state.target_primary_color = None;
        state.target_accent_color = None;
        state.clamped_spiral_speed = None;
        state.clamped_vignette_strength = None;
        state.clamped_visor_distance_m = None;
        state.clamped_ambient_hum_gain = None;
        state.last_pts_secs = Some(pts_secs);
        state.last_fired_cue_index = None;
        apply_user_mantra_fallback(&mantra_bank, pts_secs, &mut state);
        return;
    }

    let snapshot = reconstruct_snapshot(timeline, pts_secs, &safety, &comfort);
    let is_initial = state.last_pts_secs.is_none();
    let is_seek = match state.last_pts_secs {
        None => true,
        Some(prev) => {
            pts_secs < prev - 0.05 || (pts_secs - prev) > SIDECAR_SEEK_JUMP_THRESHOLD_SECS
        }
    };

    state.active_phase_label = snapshot.phase_label;
    state.clamped_ambient_hum_gain = snapshot.clamped_ambient_hum_gain;

    let desired_sig = VisualSignature {
        text: snapshot.active_text.clone(),
        text_style: snapshot.active_text_style,
        primary_color: snapshot.primary_color,
        accent_color: snapshot.accent_color,
        clamped_spiral_speed: snapshot.clamped_spiral_speed,
        clamped_vignette_strength: snapshot.clamped_vignette_strength,
        clamped_visor_distance_m: snapshot.clamped_visor_distance_m,
    };

    if is_seek {
        // Exact deterministic reconstruction on initial load or forward/backward seek
        // without spamming intermediate haptic pulses (still allow an explicit t=0.0s cue on start).
        if is_initial
            && pts_secs <= 0.15
            && let Some(latest_idx) = snapshot.latest_cue_index
        {
            let mut initial_haptic = None;
            for cue in &timeline.cues[..=latest_idx] {
                if cue.time_sec <= 0.01
                    && let Some(pulse) = cue.haptic_pulse
                {
                    initial_haptic = Some(pulse.sanitized());
                }
            }
            if let Some(pulse) = initial_haptic {
                haptics.write(CueHapticTriggerEvent {
                    intensity: pulse.intensity,
                    duration_ms: pulse.duration_ms,
                });
            }
        }
        state.active_text = snapshot.active_text;
        state.active_text_style = snapshot.active_text_style;
        state.text_age_secs = snapshot.text_age_secs;
        state.text_duration_secs = snapshot.text_duration_secs;
        state.primary_color = snapshot.primary_color;
        state.accent_color = snapshot.accent_color;
        state.target_primary_color = snapshot.primary_color;
        state.target_accent_color = snapshot.accent_color;
        state.clamped_spiral_speed = snapshot.clamped_spiral_speed;
        state.clamped_vignette_strength = snapshot.clamped_vignette_strength;
        state.clamped_visor_distance_m = snapshot.clamped_visor_distance_m;
        state.applied_visual_signature = Some(desired_sig);
        state.last_fired_cue_index = snapshot.latest_cue_index;
        state.time_since_visual_transition_secs = 0.0;
    } else {
        // Emit at most one haptic pulse per tick for newly crossed cues during normal forward playback.
        if let Some(latest_idx) = snapshot.latest_cue_index {
            let start_idx = state.last_fired_cue_index.map_or(0, |prev| prev + 1);
            if start_idx <= latest_idx {
                let mut latest_haptic = None;
                for cue in &timeline.cues[start_idx..=latest_idx] {
                    if let Some(pulse) = cue.haptic_pulse {
                        latest_haptic = Some(pulse.sanitized());
                    }
                }
                if let Some(pulse) = latest_haptic {
                    haptics.write(CueHapticTriggerEvent {
                        intensity: pulse.intensity,
                        duration_ms: pulse.duration_ms,
                    });
                }
            }
            state.last_fired_cue_index = Some(latest_idx);
        }

        let changed = state.applied_visual_signature.as_ref() != Some(&desired_sig);
        let min_dwell = min_visual_cue_dwell_secs(safety.photosensitivity_tier);
        if changed {
            if state.time_since_visual_transition_secs >= min_dwell {
                state.active_text = snapshot.active_text;
                state.active_text_style = snapshot.active_text_style;
                state.text_age_secs = snapshot.text_age_secs;
                state.text_duration_secs = snapshot.text_duration_secs;
                state.target_primary_color = snapshot.primary_color;
                state.target_accent_color = snapshot.accent_color;
                state.clamped_spiral_speed = snapshot.clamped_spiral_speed;
                state.clamped_vignette_strength = snapshot.clamped_vignette_strength;
                state.clamped_visor_distance_m = snapshot.clamped_visor_distance_m;
                state.applied_visual_signature = Some(desired_sig);
                state.time_since_visual_transition_secs = 0.0;
                state.visual_transitions_applied =
                    state.visual_transitions_applied.saturating_add(1);
            } else {
                // Anti-strobe dwell limiter: suppress rapid 20 Hz visual flips until dwell elapses.
                state.visual_transitions_suppressed =
                    state.visual_transitions_suppressed.saturating_add(1);
                if state.active_text.is_some() {
                    state.text_age_secs += dt;
                }
            }
        } else if state.active_text.is_some() {
            state.text_age_secs = snapshot.text_age_secs;
            state.text_duration_secs = snapshot.text_duration_secs;
        }

        // Smoothly slew colors bounded by active PSE temporal luminance delta cap.
        let max_color_step = safety.pse_limiter_profile().max_luminance_delta_per_sec * dt;
        state.primary_color = step_color_towards(
            state.primary_color,
            state.target_primary_color,
            max_color_step,
        );
        state.accent_color = step_color_towards(
            state.accent_color,
            state.target_accent_color,
            max_color_step,
        );
    }

    state.last_pts_secs = Some(pts_secs);

    // If the sidecar has no text cues at all (e.g. color/speed-only .comply.toml), still allow
    // the user's optional Mantra Bank to display gentle fallback text.
    let sidecar_has_any_text = timeline.cues.iter().any(|c| c.text.is_some());
    if !sidecar_has_any_text {
        apply_user_mantra_fallback(&mantra_bank, pts_secs, &mut state);
    }
}

fn apply_user_mantra_fallback(
    mantra_bank: &UserMantraBank,
    elapsed_secs: f64,
    state: &mut ActiveSidecarState,
) {
    if let Some((phrase, age, dur)) = mantra_bank.active_phrase_at(elapsed_secs) {
        if state.active_text.as_deref() != Some(phrase) {
            state.active_text = Some(phrase.to_string());
        }
        state.active_text_style = mantra_bank.style;
        state.text_age_secs = age;
        state.text_duration_secs = dur;
    } else {
        if state.active_text.is_some() {
            state.active_text = None;
        }
        state.text_age_secs = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::app::App;
    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use comply_media::{CueTimeline, MediaClock, PlaybackState, TimelineCue, parse_comply_toml};
    use comply_safety::{
        ComfortConfig, ComplySafetyPlugin, PhotosensitivityTier, ProfilePath, SafetyConfig,
    };

    use super::*;
    use crate::{ComplyDirectorPlugin, RequestSessionTransition, SessionState};

    fn setup_conditioning_app(timeline: CueTimeline) -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .add_plugins((
                bevy::time::TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .insert_resource(timeline)
            .insert_resource(MediaClock::new(48_000));

        // Boot -> IntakeLobby -> LockInSequence -> ConditioningActive.
        app.update();
        app.update();
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();
        app
    }

    #[test]
    fn executes_cues_accurately_and_reconstructs_state_on_forward_and_backward_seek() {
        let raw = r##"
schema_version = 1
title = "Seek Verification"

[defaults]
primary_color = "#102030"
accent_color = "#405060"
ambient_hum_gain = 0.18

[[cues]]
time_sec = 5.0
phase = "induction"
text = "Breathe in deeply"
text_style = "soft_drift"
primary_color = "#224466"
spiral_speed = 0.25
vignette_strength = 0.15
visor_distance_m = 2.4

[[cues]]
time_sec = 20.0
phase = "deepening"
text = "Sink deeper now"
text_style = "teleprompter"
primary_color = "#8844aa"
spiral_speed = 0.35
vignette_strength = 0.45
visor_distance_m = 1.9
haptic_pulse = { intensity = 0.4, duration_ms = 250 }
"##;
        let timeline = parse_comply_toml(raw, None).expect("parse toml");
        let mut app = setup_conditioning_app(timeline);

        // Set clock to 0.0s (before first cue -> defaults apply).
        {
            let clock = app.world().resource::<MediaClock>();
            clock.set_state(PlaybackState::Playing);
            clock.set_position_secs(0.0);
        }
        app.update();

        let s0 = app.world().resource::<ActiveSidecarState>().clone();
        assert!(s0.has_sidecar);
        assert_eq!(s0.active_text, None);
        assert!(s0.primary_color.is_some());
        assert!((s0.clamped_ambient_hum_gain.unwrap() - 0.18).abs() < 1e-4);

        // Seek forward to 21.0s -> must immediately reconstruct cue #2 without intermediate glitch.
        app.world().resource::<MediaClock>().set_position_secs(21.0);
        app.update();

        let s21 = app.world().resource::<ActiveSidecarState>().clone();
        assert_eq!(s21.active_text.as_deref(), Some("Sink deeper now"));
        assert_eq!(s21.active_text_style, MantraTextStyle::Teleprompter);
        assert_eq!(s21.active_phase_label.as_deref(), Some("deepening"));
        assert!((s21.clamped_spiral_speed.unwrap() - 0.35).abs() < 1e-4);
        assert!((s21.clamped_vignette_strength.unwrap() - 0.45).abs() < 1e-4);
        assert!((s21.clamped_visor_distance_m.unwrap() - 1.9).abs() < 1e-4);
        let c21 = s21.primary_color.unwrap();
        assert!((c21[0] - (0x88 as f32 / 255.0)).abs() < 0.01);

        // Seek backward to 6.0s -> must reconstruct cue #1 cleanly!
        app.world().resource::<MediaClock>().set_position_secs(6.0);
        app.update();

        let s6 = app.world().resource::<ActiveSidecarState>().clone();
        assert_eq!(s6.active_text.as_deref(), Some("Breathe in deeply"));
        assert_eq!(s6.active_text_style, MantraTextStyle::SoftDrift);
        assert_eq!(s6.active_phase_label.as_deref(), Some("induction"));
        assert!((s6.clamped_spiral_speed.unwrap() - 0.25).abs() < 1e-4);
        assert!((s6.clamped_vignette_strength.unwrap() - 0.15).abs() < 1e-4);
        assert!((s6.clamped_visor_distance_m.unwrap() - 2.4).abs() < 1e-4);
        let c6 = s6.primary_color.unwrap();
        assert!((c6[0] - (0x22 as f32 / 255.0)).abs() < 0.01);

        // Seek backward to 1.0s -> back to defaults, text cleared.
        app.world().resource::<MediaClock>().set_position_secs(1.0);
        app.update();

        let s1 = app.world().resource::<ActiveSidecarState>().clone();
        assert_eq!(s1.active_text, None);
        assert_eq!(s1.clamped_spiral_speed, None);
        assert_eq!(s1.clamped_vignette_strength, None);
    }

    #[test]
    fn clamps_malicious_extreme_spiral_speed_and_rapid_20hz_cue_spam() {
        // Construct a malicious 20 Hz strobe timeline (40 cues over 2.0 seconds, every 0.05s)
        // with extreme spiral_speed = 999.0, vignette = 10.0, visor_distance = 0.05m.
        let mut cues = Vec::new();
        for i in 0..40 {
            let white = i % 2 == 0;
            cues.push(TimelineCue {
                time_sec: (i as f64) * 0.05,
                end_time_sec: Some((i as f64 + 1.0) * 0.05),
                phase: Some("strobe_attack".to_string()),
                text: Some(if white {
                    "FLASH A".to_string()
                } else {
                    "FLASH B".to_string()
                }),
                text_style: Some(MantraTextStyle::RhythmicPulse),
                primary_color: Some(if white {
                    [1.0, 1.0, 1.0]
                } else {
                    [0.0, 0.0, 0.0]
                }),
                accent_color: Some(if white {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 1.0]
                }),
                spiral_speed: Some(999.0),
                vignette_strength: Some(10.0),
                visor_distance_m: Some(0.05),
                haptic_pulse: None,
            });
        }
        let timeline = CueTimeline {
            kind: SidecarKind::ComplyToml,
            source_path: None,
            title: Some("Malicious Test".to_string()),
            recommended_environment: None,
            default_end_mode: None,
            defaults: comply_media::SidecarDefaults {
                ambient_hum_gain: Some(99.0),
                ..Default::default()
            },
            cues,
        };

        let mut app = setup_conditioning_app(timeline);
        {
            let mut safety = app.world_mut().resource_mut::<SafetyConfig>();
            safety.photosensitivity_tier = PhotosensitivityTier::StrictSafe;
            let mut comfort = app.world_mut().resource_mut::<ComfortConfig>();
            comfort.enable_vignette_narrowing = true;
            comfort.max_vignette_strength = 0.55;
        }
        app.world()
            .resource::<MediaClock>()
            .set_state(PlaybackState::Playing);

        // Step smoothly through the full 2.0 seconds at 20 Hz (50ms per tick).
        for step in 0..40 {
            let t = (step as f64) * 0.05;
            app.world().resource::<MediaClock>().set_position_secs(t);
            app.update();

            let s = app.world().resource::<ActiveSidecarState>();
            if let Some(speed) = s.clamped_spiral_speed {
                assert!(
                    speed <= PhotosensitivityTier::StrictSafe.max_spiral_rad_s() + 1e-5,
                    "spiral_speed {speed} exceeded StrictSafe cap"
                );
            }
            if let Some(vig) = s.clamped_vignette_strength {
                assert!(
                    vig <= 0.55 + 1e-5,
                    "vignette_strength {vig} exceeded ComfortConfig cap"
                );
            }
            if let Some(dist) = s.clamped_visor_distance_m {
                assert!(
                    (SIDECAR_MIN_VISOR_DISTANCE_M..=SIDECAR_MAX_VISOR_DISTANCE_M).contains(&dist),
                    "visor_distance_m {dist} outside safe focal bounds"
                );
            }
            if let Some(hum) = s.clamped_ambient_hum_gain {
                assert!(
                    hum <= SIDECAR_MAX_AMBIENT_HUM_GAIN + 1e-5,
                    "ambient_hum_gain {hum} exceeded safe cap"
                );
            }
        }

        let final_state = app.world().resource::<ActiveSidecarState>();
        // Over 2.0 seconds of alternating white/black 20 Hz strobe (40 cues, 20 contrasting flips)
        // in StrictSafe (0.50s min dwell), at most 4 visual transitions may occur and >= 15 are suppressed.
        assert!(
            final_state.visual_transitions_applied <= 5,
            "20 Hz strobe cues must be rate-limited; got {} transitions",
            final_state.visual_transitions_applied
        );
        assert!(
            final_state.visual_transitions_suppressed >= 15,
            "expected dwell limiter to suppress rapid strobe cues; suppressed={}",
            final_state.visual_transitions_suppressed
        );
    }

    #[test]
    fn falls_back_to_user_mantra_bank_when_no_sidecar_is_present() {
        let mut app = setup_conditioning_app(CueTimeline::default());
        {
            let mut bank = app.world_mut().resource_mut::<UserMantraBank>();
            bank.preset = MantraBankPreset::DeepFocus;
            bank.style = MantraTextStyle::RhythmicPulse;
        }
        app.world()
            .resource::<MediaClock>()
            .set_state(PlaybackState::Playing);
        app.world().resource::<MediaClock>().set_position_secs(1.0);
        app.update();

        let state = app.world().resource::<ActiveSidecarState>();
        assert!(!state.has_sidecar);
        assert_eq!(
            state.active_text.as_deref(),
            Some("BREATHE IN... LET EVERYTHING ELSE FADE")
        );
        assert_eq!(state.active_text_style, MantraTextStyle::RhythmicPulse);
    }
}
