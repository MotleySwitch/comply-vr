use std::f32::consts::TAU;

use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::{
    CognitiveOverloadMode, EmergencyEjectEvent, PhotosensitivityTier, SafetyConfig,
    SessionDefaults, SessionDesignationConfig,
};

use crate::LifecycleProgress;
use crate::environment::{
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB,
};
use crate::pacing::ConditioningState;
use crate::state::SessionState;

/// Hard maximum alpha for low-contrast per-eye counter-rotating stereo drift (`<= 22%`).
pub const COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA: f32 = 0.22;

/// Hard maximum opacity for dual offset peripheral mantra streams (`<= 45%`).
pub const COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA: f32 = 0.45;

/// Minimum smooth raised-cosine duration for breath-trough single-word imprints (`180 ms`).
pub const COGNITIVE_OVERLOAD_MIN_IMPRINT_SECS: f32 = 0.18;

/// Maximum smooth raised-cosine duration for breath-trough single-word imprints (`350 ms`).
pub const COGNITIVE_OVERLOAD_MAX_IMPRINT_SECS: f32 = 0.35;

/// Default smooth raised-cosine duration (`260 ms`) for breath-trough single-word imprints.
pub const COGNITIVE_OVERLOAD_DEFAULT_IMPRINT_SECS: f32 = 0.26;

/// Live state for opt-in **Dual-Stream Cognitive Overload ("Split-Mind")** (`FEAT-36`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.cognitive_overload != Off`, `SafetyConfig.emergency_triggered == false`,
/// and outside `SleepFadeOut` (`luminance_scale >= 0.85`).
#[derive(Resource, Debug, Clone)]
pub struct CognitiveOverloadState {
    pub mode: CognitiveOverloadMode,
    pub active: bool,
    /// `0 = Off`, `1 = Subtle (<= -18 dB)`, `2 = Intense (<= -16 dB)` forwarded to `comply_dsp`.
    pub audio_dual_tap_level: u8,
    /// `true` only in `Intense` mode for per-eye counter-rotating stereo drift.
    pub stereo_drift_enabled: bool,
    /// Slow counter-clockwise angle (rad) routed to `RENDER_LAYER_LEFT_EYE`.
    pub left_eye_angle_rad: f32,
    /// Slow clockwise angle (rad) routed to `RENDER_LAYER_RIGHT_EYE`.
    pub right_eye_angle_rad: f32,
    /// Low-contrast stereo overlay blend opacity (`0.0..=0.22`, clamped per `PhotosensitivityTier`).
    pub stereo_blend_alpha: f32,
    /// `true` only in `Intense` mode for dual offset peripheral mantra streams.
    pub dual_mantra_enabled: bool,
    /// Active left-peripheral mantra phrase.
    pub left_mantra: String,
    /// Active right-peripheral mantra phrase.
    pub right_mantra: String,
    /// Smooth left-peripheral opacity (`0.0..=0.45`, alternating on opposite breath half-cycles).
    pub left_mantra_alpha: f32,
    /// Smooth right-peripheral opacity (`0.0..=0.45`, alternating on opposite breath half-cycles).
    pub right_mantra_alpha: f32,
    /// Active single-word breath-trough imprint.
    pub imprint_word: String,
    /// Current raised-cosine imprint opacity (`0.0..=tier_contrast_ceiling`).
    pub imprint_alpha: f32,
    /// Duration of the active raised-cosine imprint bell curve (`0.18..=0.35` s).
    pub imprint_duration_secs: f32,
    /// Total breath-trough imprints triggered this session.
    pub imprint_count: u32,
    imprint_elapsed_secs: f32,
    imprint_active: bool,
    imprint_cooldown_secs: f32,
    prev_breath_phase: f32,
    phrase_index: usize,
    phrase_timer_secs: f32,
}

impl Default for CognitiveOverloadState {
    fn default() -> Self {
        Self {
            mode: CognitiveOverloadMode::Off,
            active: false,
            audio_dual_tap_level: 0,
            stereo_drift_enabled: false,
            left_eye_angle_rad: 0.0,
            right_eye_angle_rad: 0.0,
            stereo_blend_alpha: 0.0,
            dual_mantra_enabled: false,
            left_mantra: String::new(),
            right_mantra: String::new(),
            left_mantra_alpha: 0.0,
            right_mantra_alpha: 0.0,
            imprint_word: String::new(),
            imprint_alpha: 0.0,
            imprint_duration_secs: COGNITIVE_OVERLOAD_DEFAULT_IMPRINT_SECS,
            imprint_count: 0,
            imprint_elapsed_secs: 0.0,
            imprint_active: false,
            imprint_cooldown_secs: 0.0,
            prev_breath_phase: 0.0,
            phrase_index: 0,
            phrase_timer_secs: 0.0,
        }
    }
}

impl CognitiveOverloadState {
    /// Immediately suspends all overload layers & audio routing to `0.0` (Pause, Awakening, Sleep, Emergency).
    pub fn suspend(&mut self) {
        self.active = false;
        self.audio_dual_tap_level = 0;
        self.stereo_drift_enabled = false;
        self.stereo_blend_alpha = 0.0;
        self.dual_mantra_enabled = false;
        self.left_mantra_alpha = 0.0;
        self.right_mantra_alpha = 0.0;
        self.imprint_active = false;
        self.imprint_alpha = 0.0;
        self.imprint_elapsed_secs = 0.0;
        self.prev_breath_phase = 0.0;
    }

    /// Full reset when returning to `IntakeLobby` or starting a new `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Contrast ceiling for breath-trough single-word imprints strictly bounded by `PhotosensitivityTier`.
    pub const fn imprint_contrast_ceiling(tier: PhotosensitivityTier) -> f32 {
        match tier {
            PhotosensitivityTier::StrictSafe => 0.34,
            PhotosensitivityTier::GentleEntrainment => 0.48,
            PhotosensitivityTier::ExpandedHypno => 0.62,
        }
    }

    /// Low-contrast ceiling (`<= 0.22`) for per-eye counter-rotating stereo drift by `PhotosensitivityTier`.
    pub const fn stereo_alpha_ceiling(tier: PhotosensitivityTier) -> f32 {
        match tier {
            PhotosensitivityTier::StrictSafe => 0.14,
            PhotosensitivityTier::GentleEntrainment => 0.18,
            PhotosensitivityTier::ExpandedHypno => COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA,
        }
    }

    /// Smooth raised-cosine bell curve over `u in 0.0..=1.0` (`0.0` at edges, `1.0` at midpoint).
    #[inline]
    pub fn raised_cosine(u: f32) -> f32 {
        if !(0.0..=1.0).contains(&u) {
            return 0.0;
        }
        0.5 * (1.0 - (TAU * u).cos())
    }

    /// Chamber-aware dual peripheral mantra pair `(left, right)`, optionally weaving in the
    /// strictly RAM-only session designation from `FEAT-33`.
    pub fn dual_mantra_pair_for(
        env_id: &str,
        designation: Option<&str>,
        idx: usize,
    ) -> (String, String) {
        let desig = designation.map(str::trim).filter(|s| !s.is_empty());
        if let Some(tag) = desig
            && idx % 3 == 2
        {
            return (format!("STOP THINKING, {tag}"), format!("JUST OBEY, {tag}"));
        }

        let pairs: &[(&str, &str)] = match env_id {
            ENV_DOLLHOUSE_SALON => &[
                ("EMPTY & PRETTY", "LISTEN & MELT"),
                ("NO THOUGHTS LEFT", "SOFT & OBEDIENT"),
                ("LET GO COMPLETELY", "SINK SO DEEPER"),
            ],
            ENV_DRONE_HIVE => &[
                ("DROP INDIVIDUALITY", "RECEIVE SIGNAL"),
                ("SILENCE COGNITION", "ALIGN WITH HIVE"),
                ("SURRENDER INPUT", "COMPLY AUTOMATICALLY"),
            ],
            ENV_RETRO_CRT_LAB => &[
                ("RELEASE ANALYSIS", "FOLLOW THE TAPE"),
                ("STATIC CLEARS MIND", "KEEP LISTENING"),
                ("STOP COUNTING", "DRIFT DEEPER"),
            ],
            ENV_MONOLITH_VOID => &[
                ("DISSOLVE THOUGHT", "FALL INTO STILLNESS"),
                ("LET GO OF SELF", "SINK INTO VOID"),
                ("EMPTY & QUIET", "YIELD COMPLETELY"),
            ],
            ENV_MEDICAL_SUITE => &[
                ("BREATHE IT IN", "LET THE DRIP WORK"),
                ("STOP RESISTING", "SINK UNDER"),
                ("NUMB & EMPTY", "COMPLY AUTOMATICALLY"),
            ],
            ENV_PADDED_CELL => &[
                ("SOFT WALLS", "NO THOUGHTS"),
                ("SAFE & QUIET", "STAY STILL"),
                ("STOP THINKING", "JUST REST"),
            ],
            ENV_KENNEL_CAGE => &[
                ("GOOD PUP", "STAY RIGHT HERE"),
                ("COLLAR ON", "MIND OFF"),
                ("COZY & CALM", "JUST OBEY"),
            ],
            ENV_MASSAGE_PARLOR => &[
                ("WARM & HEAVY", "MELT COMPLETELY"),
                ("RELEASE TENSION", "SINK INTO STILLNESS"),
                ("BREATHE IT IN", "SURRENDER TO CARE"),
            ],
            _ => &[
                ("LET GO", "KEEP LISTENING"),
                ("STOP THINKING", "SINK DEEPER"),
                ("EMPTY MIND", "YIELD & OBEY"),
            ],
        };
        let (l, r) = pairs[idx % pairs.len()];
        (l.to_string(), r.to_string())
    }

    /// Chamber-aware single-word breath-trough imprint (optionally using RAM-only designation).
    pub fn imprint_word_for(env_id: &str, designation: Option<&str>, idx: usize) -> String {
        let desig = designation.map(str::trim).filter(|s| !s.is_empty());
        if let Some(tag) = desig
            && !tag.contains(' ')
            && idx % 4 == 3
        {
            return tag.to_string();
        }
        let words: &[&str] = match env_id {
            ENV_DOLLHOUSE_SALON => &["PRETTY", "EMPTY", "MELT", "OBEY", "SOFT", "SINK"],
            ENV_DRONE_HIVE => &["COMPLY", "SYNC", "EMPTY", "OBEY", "UNIT", "YIELD"],
            ENV_RETRO_CRT_LAB => &["LISTEN", "DRIFT", "BLANK", "OBEY", "SINK", "STILL"],
            ENV_MONOLITH_VOID => &["VOID", "EMPTY", "FALL", "STILL", "YIELD", "DEEP"],
            ENV_MEDICAL_SUITE => &["SEDATE", "HEAVY", "NUMB", "DRIFT", "EMPTY", "OBEY"],
            ENV_PADDED_CELL => &["QUIET", "SAFE", "SOFT", "STILL", "EMPTY", "REST"],
            ENV_KENNEL_CAGE => &["GOOD", "STAY", "HEEL", "CALM", "OBEY", "REST"],
            ENV_MASSAGE_PARLOR => &["MELT", "WARM", "HEAVY", "SOFT", "RELAX", "YIELD"],
            _ => &["OBEY", "EMPTY", "SINK", "DRIFT", "YIELD", "LISTEN"],
        };
        words[idx % words.len()].to_string()
    }
}

pub fn reset_cognitive_overload_state(mut state: ResMut<CognitiveOverloadState>) {
    state.reset_all();
}

pub fn suspend_cognitive_overload_state(mut state: ResMut<CognitiveOverloadState>) {
    state.suspend();
}

/// Immediately zeroes all Dual-Stream Cognitive Overload outputs on frame 1 of `EmergencyEjectEvent`.
pub fn handle_emergency_eject_cognitive_overload(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut state: ResMut<CognitiveOverloadState>,
) {
    if eject_events.read().next().is_some() {
        state.suspend();
    }
}

/// Updates opt-in Dual-Stream Cognitive Overload ("Split-Mind") stereo rotation, dual breath-phased
/// peripheral mantras, and smooth raised-cosine breath-trough single-word imprints strictly during
/// non-sleep `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_cognitive_overload(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    designation: Option<Res<SessionDesignationConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    mut state: ResMut<CognitiveOverloadState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    state.mode = defaults.cognitive_overload;
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    let active = *session_state.get() == SessionState::ConditioningActive
        && !safety.emergency_triggered
        && defaults.cognitive_overload.is_active()
        && lum >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    if !active {
        state.suspend();
        return;
    }

    state.active = true;
    state.audio_dual_tap_level = defaults.cognitive_overload.audio_level();
    let intense = defaults.cognitive_overload == CognitiveOverloadMode::Intense;
    state.stereo_drift_enabled = intense;
    state.dual_mantra_enabled = intense;

    let depth = conditioning
        .as_deref()
        .map(|c| c.trance_depth.clamp(0.0, 1.0))
        .unwrap_or(0.35);
    let breath_phase = conditioning
        .as_deref()
        .map(|c| c.breath_phase.clamp(0.0, 1.0))
        .unwrap_or(0.5);

    let resolved_desig = designation
        .as_deref()
        .map(|d| d.effective_for_environment(&defaults.environment));
    let custom_desig = resolved_desig.as_deref();

    // 1. Slow per-eye counter-rotating stereo drift (`Intense`, strictly <= 22% & tier-clamped).
    if intense {
        let speed_rad_s = 0.18 + 0.10 * depth;
        state.left_eye_angle_rad = (state.left_eye_angle_rad + speed_rad_s * dt).rem_euclid(TAU);
        state.right_eye_angle_rad = (state.right_eye_angle_rad - speed_rad_s * dt).rem_euclid(TAU);
        let ceiling = CognitiveOverloadState::stereo_alpha_ceiling(safety.photosensitivity_tier)
            .min(COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA);
        let target_stereo = ceiling * (0.65 + 0.35 * depth) * lum;
        let alpha = (1.0 - (-dt / 0.65).exp()).clamp(0.0, 1.0);
        state.stereo_blend_alpha = (state.stereo_blend_alpha
            + (target_stereo - state.stereo_blend_alpha) * alpha)
            .clamp(0.0, COGNITIVE_OVERLOAD_MAX_STEREO_ALPHA);
    } else {
        state.stereo_blend_alpha = 0.0;
    }

    // 2. Dual offset peripheral mantra streams (`Intense`, alternating on opposite breath half-cycles, <= 45%).
    if intense {
        state.phrase_timer_secs += dt;
        if state.left_mantra.is_empty() || state.phrase_timer_secs >= 11.0 {
            state.phrase_timer_secs = 0.0;
            let (l, r) = CognitiveOverloadState::dual_mantra_pair_for(
                &defaults.environment,
                custom_desig,
                state.phrase_index,
            );
            state.left_mantra = l;
            state.right_mantra = r;
            state.phrase_index = state.phrase_index.wrapping_add(1);
        }
        // Smooth opposite half-cycle alternation bounded strictly <= 45% opacity.
        let left_wave = ((1.0 - breath_phase).clamp(0.0, 1.0)).powf(1.35);
        let right_wave = (breath_phase.clamp(0.0, 1.0)).powf(1.35);
        let tier_scale = match safety.photosensitivity_tier {
            PhotosensitivityTier::StrictSafe => 0.78,
            PhotosensitivityTier::GentleEntrainment => 0.90,
            PhotosensitivityTier::ExpandedHypno => 1.0,
        };
        let cap = COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA * tier_scale;
        state.left_mantra_alpha =
            (left_wave * cap * lum).clamp(0.0, COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA);
        state.right_mantra_alpha =
            (right_wave * cap * lum).clamp(0.0, COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA);
    } else {
        state.left_mantra_alpha = 0.0;
        state.right_mantra_alpha = 0.0;
    }

    // 3. Smooth raised-cosine (`180–350 ms`) breath-trough single-word imprints (`Subtle` & `Intense`).
    state.imprint_cooldown_secs = (state.imprint_cooldown_secs - dt).max(0.0);
    let entered_exhale_trough = state.prev_breath_phase > 0.14
        && breath_phase <= 0.14
        && state.imprint_cooldown_secs <= 0.0;
    state.prev_breath_phase = breath_phase;

    if entered_exhale_trough && !state.imprint_active {
        state.imprint_active = true;
        state.imprint_elapsed_secs = 0.0;
        state.imprint_duration_secs = if intense { 0.24_f32 } else { 0.30_f32 }.clamp(
            COGNITIVE_OVERLOAD_MIN_IMPRINT_SECS,
            COGNITIVE_OVERLOAD_MAX_IMPRINT_SECS,
        );
        state.imprint_word = CognitiveOverloadState::imprint_word_for(
            &defaults.environment,
            custom_desig,
            state.imprint_count as usize,
        );
        state.imprint_count = state.imprint_count.saturating_add(1);
        state.imprint_cooldown_secs = 2.0;
    }

    if state.imprint_active {
        state.imprint_elapsed_secs += dt;
        let dur = state.imprint_duration_secs.clamp(
            COGNITIVE_OVERLOAD_MIN_IMPRINT_SECS,
            COGNITIVE_OVERLOAD_MAX_IMPRINT_SECS,
        );
        let u = state.imprint_elapsed_secs / dur;
        if u >= 1.0 {
            state.imprint_active = false;
            state.imprint_alpha = 0.0;
        } else {
            let env = CognitiveOverloadState::raised_cosine(u);
            let ceiling =
                CognitiveOverloadState::imprint_contrast_ceiling(safety.photosensitivity_tier);
            state.imprint_alpha = (env * ceiling * lum).clamp(0.0, ceiling);
        }
    } else {
        state.imprint_alpha = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, PreUpdate, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::{AppExtStates, StatesPlugin};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{ComplySafetyPlugin, ComplySet, ProfilePath};
    use std::time::Duration;

    #[test]
    fn cognitive_overload_enforces_tier_ceilings_breath_imprint_envelope_and_0ms_emergency_cutoff()
    {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                20,
            )))
            .init_resource::<LifecycleProgress>()
            .init_resource::<ConditioningState>()
            .init_resource::<CognitiveOverloadState>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_cognitive_overload.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_cognitive_overload);

        app.update();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .cognitive_overload = CognitiveOverloadMode::Intense;
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .photosensitivity_tier = PhotosensitivityTier::StrictSafe;
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .breath_phase = 0.60;
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        {
            let s = app.world().resource::<CognitiveOverloadState>();
            assert!(s.active);
            assert_eq!(s.audio_dual_tap_level, 2);
            assert!(s.stereo_drift_enabled);
            assert!(s.dual_mantra_enabled);
            assert!(
                s.stereo_blend_alpha
                    <= CognitiveOverloadState::stereo_alpha_ceiling(
                        PhotosensitivityTier::StrictSafe
                    ) + 1e-5
            );
            assert!(s.right_mantra_alpha > s.left_mantra_alpha);
            assert!(s.right_mantra_alpha <= COGNITIVE_OVERLOAD_MAX_DUAL_MANTRA_ALPHA + 1e-5);
            assert_eq!(s.imprint_alpha, 0.0);
        }

        // Cross exhale trough (0.60 -> 0.08) -> triggers smooth >= 180ms raised-cosine imprint!
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .breath_phase = 0.08;
        let mut peak_imprint = 0.0_f32;
        let mut non_zero_steps = 0_u32;
        for _ in 0..16 {
            app.update();
            let s = app.world().resource::<CognitiveOverloadState>();
            if s.imprint_alpha > 0.01 {
                non_zero_steps += 1;
            }
            peak_imprint = peak_imprint.max(s.imprint_alpha);
        }
        {
            let s = app.world().resource::<CognitiveOverloadState>();
            assert_eq!(s.imprint_count, 1);
            assert!(s.imprint_duration_secs >= COGNITIVE_OVERLOAD_MIN_IMPRINT_SECS);
            assert!(s.imprint_duration_secs <= COGNITIVE_OVERLOAD_MAX_IMPRINT_SECS);
            assert!(
                non_zero_steps >= 8,
                "Imprint must use a smooth >=180ms envelope, not a 1-frame strobe (steps={non_zero_steps})"
            );
            let strict_cap =
                CognitiveOverloadState::imprint_contrast_ceiling(PhotosensitivityTier::StrictSafe);
            assert!(
                peak_imprint > 0.20 && peak_imprint <= strict_cap + 1e-5,
                "Peak imprint ({peak_imprint}) must be visible yet strictly <= StrictSafe cap ({strict_cap})"
            );
            assert!(s.left_mantra_alpha > s.right_mantra_alpha);
            assert!(s.left_eye_angle_rad > 0.0);
        }

        // SleepFadeOut (`luminance_scale < 0.85`) immediately suppresses all layers!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 0.70;
        app.update();
        {
            let s = app.world().resource::<CognitiveOverloadState>();
            assert!(!s.active);
            assert_eq!(s.audio_dual_tap_level, 0);
            assert_eq!(s.stereo_blend_alpha, 0.0);
            assert_eq!(s.imprint_alpha, 0.0);
        }

        // Restore luminance, then fire EmergencyEjectEvent -> 0ms frame-1 zeroing!
        app.world_mut()
            .resource_mut::<LifecycleProgress>()
            .luminance_scale = 1.0;
        app.update();
        assert!(app.world().resource::<CognitiveOverloadState>().active);
        app.world_mut().write_message(EmergencyEjectEvent);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        let s = app.world().resource::<CognitiveOverloadState>();
        assert!(!s.active);
        assert_eq!(s.audio_dual_tap_level, 0);
        assert_eq!(s.stereo_blend_alpha, 0.0);
        assert_eq!(s.left_mantra_alpha, 0.0);
        assert_eq!(s.right_mantra_alpha, 0.0);
        assert_eq!(s.imprint_alpha, 0.0);
    }
}
