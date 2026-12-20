use std::f32::consts::TAU;

use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::time::Time;
use comply_dsp::{AudioTelemetry, MicBreathTelemetry};
use comply_media::MediaClock;
use comply_safety::{EndBehavior, SessionDefaults};
use comply_xr::XrTelemetry;

use crate::focus_lock::ForcedFocusLockState;
use crate::fractionation::FractionationState;
use crate::nod_compliance::NodComplianceState;

/// Fallback session arc duration (seconds) when playing streams/media without a known duration.
pub const FALLBACK_ARC_DURATION_SECS: f32 = 600.0;

/// Maximum normalized progress held indefinitely in media-free Open-Ended Mode (`FEAT-46`),
/// keeping the session deeply settled in [`ConditioningPhase::Peak`] (`0.65..0.90`).
pub const OPEN_ENDED_PEAK_PROGRESS_CAP: f32 = 0.78;

/// Indicates whether the active session is driven by attached local media or open-ended
/// media-free visuals, mantras, and chamber ambience (`FEAT-46`).
#[derive(Resource, Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum SessionMediaMode {
    #[default]
    AttachedMedia,
    OpenEndedNoMedia,
}

impl SessionMediaMode {
    pub const fn is_open_ended(self) -> bool {
        matches!(self, Self::OpenEndedNoMedia)
    }
}

/// Gaze angular deviation deadzone (degrees) granting full focus credit.
pub const GAZE_DEADZONE_DEG: f32 = 12.0;

/// Gaze angular deviation threshold (degrees) beyond which the user is looking away.
pub const GAZE_LOOK_AWAY_DEG: f32 = 32.0;

/// Four automatic macro-phases dividing any media duration into a smooth conditioning arc.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum ConditioningPhase {
    /// `0% – 20%`: Chamber settles; gentle rhythmic breathing pacer; peripheral dimming begins.
    #[default]
    Induction,
    /// `20% – 65%`: Visual shaders deepen; chamber ambient lighting intensifies; resistance drains.
    Deepening,
    /// `65% – 90%`: Maximum immersion; minimal HUD clutter; deepest spiral/tunnel layering.
    Peak,
    /// `90% – 100%`: Prepares for Awakening (warm lift) or SleepFadeOut (calm deceleration).
    Transition,
}

impl ConditioningPhase {
    pub fn from_progress(progress: f32) -> Self {
        let p = progress.clamp(0.0, 1.0);
        if p < 0.20 {
            Self::Induction
        } else if p < 0.65 {
            Self::Deepening
        } else if p < 0.90 {
            Self::Peak
        } else {
            Self::Transition
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Induction => "INDUCTION",
            Self::Deepening => "DEEPENING",
            Self::Peak => "PEAK CONDITIONING",
            Self::Transition => "TRANSITION",
        }
    }
}

/// Continuously interpolated macro-phase target parameters for a given normalized progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaseTargets {
    pub phase: ConditioningPhase,
    /// Macro shader depth target (`0.0..=1.0`).
    pub shader_depth: f32,
    /// Chamber lighting warmth (`0.0` cool clinical -> `0.5` deep indigo -> `1.0` warm gold).
    pub lighting_warmth: f32,
    /// Calm meditative breathing pacer frequency in Hz (`0.06..=0.16 Hz`, strictly non-strobing).
    pub breathing_pacer_hz: f32,
    /// Relative spiral/tunnel tempo multiplier (`0.35..=1.20`, always clamped by `SafetyConfig`).
    pub spiral_tempo_scale: f32,
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Evaluates smoothly interpolated macro-phase targets at normalized session progress `p` (`0..=1`).
///
/// Uses continuous cubic Hermite interpolation across the `20%`, `65%`, and `90%` phase boundaries
/// so shader depth, lighting warmth, and breathing-pacer tempo transition seamlessly with zero snaps.
pub fn evaluate_phase_targets(progress: f32, end_behavior: EndBehavior) -> PhaseTargets {
    let p = progress.clamp(0.0, 1.0);
    let phase = ConditioningPhase::from_progress(p);

    // Smooth knot blending weights across the 4 macro-phases:
    //   0.00 -> 0.20 (Induction -> Deepening)
    //   0.20 -> 0.65 (Deepening -> Peak)
    //   0.65 -> 0.90 (Peak hold)
    //   0.90 -> 1.00 (Peak -> Transition)
    let w_deepen = smoothstep(0.14, 0.28, p);
    let w_peak = smoothstep(0.56, 0.72, p);
    let w_trans = smoothstep(0.86, 0.98, p);

    let (trans_depth, trans_warmth, trans_breath_hz, trans_tempo) = match end_behavior {
        EndBehavior::Aftercare => (0.38, 0.92, 0.115, 0.62),
        EndBehavior::SleepFade => (0.14, 0.22, 0.065, 0.35),
    };

    // Start in Induction baseline, then blend smoothly through Deepening -> Peak -> Transition.
    let mut shader_depth = lerp(0.26, 0.64, w_deepen);
    shader_depth = lerp(shader_depth, 0.92, w_peak);
    shader_depth = lerp(shader_depth, trans_depth, w_trans);

    let mut lighting_warmth = lerp(0.12, 0.38, w_deepen);
    lighting_warmth = lerp(lighting_warmth, 0.56, w_peak);
    lighting_warmth = lerp(lighting_warmth, trans_warmth, w_trans);

    let mut breathing_pacer_hz = lerp(0.140, 0.108, w_deepen);
    breathing_pacer_hz = lerp(breathing_pacer_hz, 0.085, w_peak);
    breathing_pacer_hz = lerp(breathing_pacer_hz, trans_breath_hz, w_trans);

    let mut spiral_tempo_scale = lerp(0.72, 0.98, w_deepen);
    spiral_tempo_scale = lerp(spiral_tempo_scale, 1.14, w_peak);
    spiral_tempo_scale = lerp(spiral_tempo_scale, trans_tempo, w_trans);

    PhaseTargets {
        phase,
        shader_depth: shader_depth.clamp(0.0, 1.0),
        lighting_warmth: lighting_warmth.clamp(0.0, 1.0),
        breathing_pacer_hz: breathing_pacer_hz.clamp(0.05, 0.20),
        spiral_tempo_scale: spiral_tempo_scale.clamp(0.25, 1.25),
    }
}

/// Tunable pacing constants for [`ConditioningState`] integration.
#[derive(Resource, Debug, Clone, Copy)]
pub struct PacingConfig {
    /// Fallback duration (seconds) used when loaded media has no known duration.
    pub fallback_duration_secs: f32,
    /// Base rate per second at which `trance_depth` climbs during calm, focused stillness.
    pub trance_rise_rate: f32,
    /// Gentle decay rate per second when looking away or moving actively.
    pub trance_decay_rate: f32,
    /// Passive surrender drain rate on `diegetic_resistance` per second of deep stillness.
    pub passive_resistance_drain_rate: f32,
}

impl Default for PacingConfig {
    fn default() -> Self {
        Self {
            fallback_duration_secs: FALLBACK_ARC_DURATION_SECS,
            trance_rise_rate: 0.0155,
            trance_decay_rate: 0.022,
            passive_resistance_drain_rate: 0.014,
        }
    }
}

/// Live Session Director pacing, passive surrender, and trance-depth state.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ConditioningState {
    /// Normalized playback position across the session (`0.0..=1.0`).
    pub normalized_progress: f32,
    /// Active macro-phase (`Induction`, `Deepening`, `Peak`, `Transition`).
    pub phase: ConditioningPhase,
    /// Smoothed physical stillness score (`0.0` active motion -> `1.0` deeply still).
    pub stillness_score: f32,
    /// Continuous trance-depth proxy (`0.0..=1.0`) rewarded by stillness & focused gaze.
    pub trance_depth: f32,
    /// Diegetic resistance meter (`1.0` full resistance -> `0.0` complete surrender).
    pub diegetic_resistance: f32,

    // Smoothly modulated downstream targets for visualizers, chamber lights, and telemetry HUD.
    pub shader_depth: f32,
    pub lighting_warmth: f32,
    pub breathing_pacer_hz: f32,
    pub breathing_pacer_phase: f32,
    /// Normalized breathing phase (`0.0..=1.0`), smoothly blended with opt-in local mic breath sync
    /// when `mic_breath_sync_blend > 0.0` and falling back seamlessly to timed pacing otherwise.
    pub breath_phase: f32,
    /// Current crossfade blend weight (`0.0` timed pacer -> `1.0` live RAM-only mic breath sync).
    pub mic_breath_sync_blend: f32,
    /// Smooth breathing wave (`0.0..=1.0`), mirrored from `breath_phase` for chamber lights & HUD.
    pub breathing_pacer_value: f32,
    pub spiral_tempo_scale: f32,
    /// Progressive peripheral HUD alpha (`~0.92` at start -> `~0.10` at deep trance).
    pub telemetry_hud_opacity: f32,

    /// Cumulative seconds of calm focused stillness in this session.
    pub focused_still_secs: f32,
    /// Cumulative active conditioning elapsed seconds (excluding pause).
    pub session_elapsed_secs: f32,
    /// True while running in media-free Open-Ended Mode (`SessionMediaMode::OpenEndedNoMedia`; `FEAT-46`).
    pub open_ended_mode: bool,

    /// Unmodulated EMA baselines so per-frame synergy modifiers never compound.
    pub base_lighting_warmth: f32,
    pub base_spiral_tempo_scale: f32,
}

impl Default for ConditioningState {
    fn default() -> Self {
        let initial = evaluate_phase_targets(0.0, EndBehavior::Aftercare);
        Self {
            normalized_progress: 0.0,
            phase: initial.phase,
            stillness_score: 0.5,
            trance_depth: 0.0,
            diegetic_resistance: 1.0,
            shader_depth: initial.shader_depth,
            lighting_warmth: initial.lighting_warmth,
            breathing_pacer_hz: initial.breathing_pacer_hz,
            breathing_pacer_phase: 0.0,
            breath_phase: 0.0,
            mic_breath_sync_blend: 0.0,
            breathing_pacer_value: 0.0,
            spiral_tempo_scale: initial.spiral_tempo_scale,
            telemetry_hud_opacity: 0.92,
            focused_still_secs: 0.0,
            session_elapsed_secs: 0.0,
            open_ended_mode: false,
            base_lighting_warmth: initial.lighting_warmth,
            base_spiral_tempo_scale: initial.spiral_tempo_scale,
        }
    }
}

impl ConditioningState {
    /// Resets all pacing, stillness, resistance, and trance-depth metrics cleanly for a new session.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Computes gaze focus weight (`1.0` inside `< 12°` deadzone, `0.0` at `>= 32°` look-away).
    pub fn gaze_focus_factor(gaze_deviation_deg: f32) -> f32 {
        let deg = gaze_deviation_deg.abs();
        if deg <= GAZE_DEADZONE_DEG {
            1.0
        } else if deg >= GAZE_LOOK_AWAY_DEG {
            0.0
        } else {
            let t = (deg - GAZE_DEADZONE_DEG) / (GAZE_LOOK_AWAY_DEG - GAZE_DEADZONE_DEG);
            (1.0 - t * 0.75).clamp(0.0, 1.0)
        }
    }

    /// Advances all pacing & passive-surrender curves by one frame `dt` (seconds).
    pub fn step(
        &mut self,
        dt_secs: f32,
        media_progress: Option<f32>,
        xr: &XrTelemetry,
        audio: &AudioTelemetry,
        end_behavior: EndBehavior,
        config: &PacingConfig,
    ) {
        let dt = dt_secs.clamp(0.0, 0.25);
        if dt <= 0.0 {
            return;
        }

        self.session_elapsed_secs += dt;

        // 1. Resolve normalized progress (from MediaClock if duration known, else fallback arc).
        // In Open-Ended media-free mode, cap progress at `0.78` so the session settles into Peak
        // and holds indefinitely until the subject chooses to exit via Safeword or Meta-Pause.
        self.normalized_progress = if self.open_ended_mode {
            (self.session_elapsed_secs / config.fallback_duration_secs.max(10.0))
                .clamp(0.0, OPEN_ENDED_PEAK_PROGRESS_CAP)
        } else {
            match media_progress {
                Some(p) if p.is_finite() => p.clamp(0.0, 1.0),
                _ => (self.session_elapsed_secs / config.fallback_duration_secs.max(10.0))
                    .clamp(0.0, 1.0),
            }
        };

        // 2. Smoothly integrate HMD/controller stillness score (`~1.2s` smoothing tau).
        let raw_stillness = xr.stillness_metric.clamp(0.0, 1.0);
        let hand_factor = if xr.controllers_idle { 1.0 } else { 0.85 };
        let target_stillness = (raw_stillness * hand_factor).clamp(0.0, 1.0);
        let still_alpha = (1.0 - (-dt / 1.2).exp()).clamp(0.0, 1.0);
        self.stillness_score += (target_stillness - self.stillness_score) * still_alpha;

        // 3. Integrate calm focused stillness into `trance_depth` and drain `diegetic_resistance`.
        let gaze_focus = Self::gaze_focus_factor(xr.gaze_deviation_deg);
        let calm_quality = self.stillness_score * gaze_focus;

        if calm_quality >= 0.45 {
            self.focused_still_secs += dt;
            let vocal_boost = 1.0 + 0.15 * audio.vocal_energy.clamp(0.0, 1.0);
            let rise = config.trance_rise_rate * calm_quality * vocal_boost * dt;
            self.trance_depth = (self.trance_depth + rise).clamp(0.0, 1.0);

            // Passive surrender gently drains diegetic resistance while deepening.
            let drain = config.passive_resistance_drain_rate * (0.45 + 0.55 * calm_quality) * dt;
            self.diegetic_resistance = (self.diegetic_resistance - drain).clamp(0.0, 1.0);
        } else if calm_quality < 0.25 {
            // Moving actively or looking away eases trance depth gently without snapping.
            let decay_scale = 1.0 - (calm_quality / 0.25);
            self.trance_depth =
                (self.trance_depth - config.trance_decay_rate * decay_scale * dt).clamp(0.0, 1.0);
        }

        // 4. Evaluate smooth 4-phase macro-targets and combine with live `trance_depth`.
        let targets = evaluate_phase_targets(self.normalized_progress, end_behavior);
        self.phase = targets.phase;

        let blend_alpha = (1.0 - (-dt / 1.5).exp()).clamp(0.0, 1.0);
        // Deep stillness & trance reward adds up to +0.35 extra shader layering richness.
        let desired_shader_depth =
            (targets.shader_depth * 0.68 + self.trance_depth * 0.38).clamp(0.0, 1.0);
        self.shader_depth += (desired_shader_depth - self.shader_depth) * blend_alpha;
        self.base_lighting_warmth +=
            (targets.lighting_warmth - self.base_lighting_warmth) * blend_alpha;
        self.lighting_warmth = self.base_lighting_warmth;
        self.breathing_pacer_hz +=
            (targets.breathing_pacer_hz - self.breathing_pacer_hz) * blend_alpha;
        self.base_spiral_tempo_scale +=
            (targets.spiral_tempo_scale - self.base_spiral_tempo_scale) * blend_alpha;
        self.spiral_tempo_scale = self.base_spiral_tempo_scale;

        // Advance continuous slow breathing pacer oscillator.
        self.breathing_pacer_phase =
            (self.breathing_pacer_phase + TAU * self.breathing_pacer_hz * dt).rem_euclid(TAU);
        let timed_breath = 0.5 - 0.5 * self.breathing_pacer_phase.cos();
        self.breath_phase = timed_breath;
        self.breathing_pacer_value = timed_breath;

        // 5. Progressively declutter peripheral telemetry HUD as trance deepens (`0.92 -> 0.10`).
        let desired_hud_opacity = lerp(0.92, 0.10, smoothstep(0.10, 0.85, self.trance_depth));
        let hud_alpha = (1.0 - (-dt / 2.0).exp()).clamp(0.0, 1.0);
        self.telemetry_hud_opacity +=
            (desired_hud_opacity - self.telemetry_hud_opacity) * hud_alpha;
    }

    /// Gently blends optional RAM-only microphone breath telemetry into [`Self::breath_phase`]
    /// and [`Self::breathing_pacer_value`], smoothly falling back to timed pacing whenever the
    /// microphone is disabled, quiet, or noisy.
    pub fn apply_mic_breath(&mut self, dt_secs: f32, mic: &MicBreathTelemetry) {
        let dt = dt_secs.clamp(0.0, 0.25);
        let target_blend = if mic.stream_open && mic.signal_valid {
            mic.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tau = if target_blend > self.mic_breath_sync_blend {
            1.2
        } else {
            1.0
        };
        let alpha = (1.0 - (-dt / tau).exp()).clamp(0.0, 1.0);
        self.mic_breath_sync_blend += (target_blend - self.mic_breath_sync_blend) * alpha;

        let timed = 0.5 - 0.5 * self.breathing_pacer_phase.cos();
        let mic_phase = if mic.breath_phase.is_finite() {
            mic.breath_phase.clamp(0.0, 1.0)
        } else {
            timed
        };
        self.breath_phase = lerp(timed, mic_phase, self.mic_breath_sync_blend).clamp(0.0, 1.0);
        self.breathing_pacer_value = self.breath_phase;
    }
}

/// Resets [`ConditioningState`] cleanly on starting a new session (`LockInSequence`) or returning
/// to `IntakeLobby` (never called on `PausedSafeOverlay -> ConditioningActive`).
pub fn reset_conditioning_state(mut conditioning: ResMut<ConditioningState>) {
    conditioning.reset();
}

/// Updates [`ConditioningState`] every frame while in `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_conditioning_pacing(
    time: Option<Res<Time>>,
    config: Res<PacingConfig>,
    defaults: Res<SessionDefaults>,
    media_mode: Option<Res<SessionMediaMode>>,
    clock: Option<Res<MediaClock>>,
    xr: Option<Res<XrTelemetry>>,
    audio: Option<Res<AudioTelemetry>>,
    mic_breath: Option<Res<MicBreathTelemetry>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    fractionation: Option<Res<FractionationState>>,
    mut nod_compliance: Option<ResMut<NodComplianceState>>,
    mut conditioning: ResMut<ConditioningState>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    conditioning.open_ended_mode = media_mode.as_deref().is_some_and(|m| m.is_open_ended());
    let media_progress = if conditioning.open_ended_mode {
        None
    } else {
        clock.as_deref().and_then(|c| {
            if c.duration_secs().is_some_and(|d| d > 1.0) {
                Some(c.normalized_progress())
            } else {
                None
            }
        })
    };
    let xr_val = xr.as_deref().copied().unwrap_or_default();
    let audio_val = audio.as_deref().copied().unwrap_or_default();

    let mut effective_config = *config;
    if let Some(fl) = focus_lock.as_deref()
        && fl.active
        && fl.depth_rate_bonus > 0.0
    {
        effective_config.trance_rise_rate *= 1.0 + fl.depth_rate_bonus.clamp(0.0, 0.25);
    }

    conditioning.step(
        dt,
        media_progress,
        &xr_val,
        &audio_val,
        defaults.end_behavior,
        &effective_config,
    );
    if let Some(fl) = focus_lock.as_deref()
        && fl.active
        && fl.locked_on
        && fl.depth_rate_bonus > 0.0
    {
        conditioning.lighting_warmth = (conditioning.base_lighting_warmth
            + 0.08 * (fl.depth_rate_bonus / 0.25))
            .clamp(0.0, 1.0);
    }
    if let Some(frac) = fractionation.as_deref()
        && frac.active
    {
        if frac.depth_floor_bonus > 0.0 {
            conditioning.trance_depth = conditioning
                .trance_depth
                .max(frac.depth_floor_bonus.clamp(0.0, 0.85));
            conditioning.shader_depth = conditioning
                .shader_depth
                .max((frac.depth_floor_bonus * 0.90).clamp(0.0, 0.85));
        }
        conditioning.spiral_tempo_scale =
            (conditioning.base_spiral_tempo_scale * frac.visualizer_velocity_mul).clamp(0.25, 1.45);
    }
    if let Some(nod) = nod_compliance.as_deref_mut()
        && nod.pending_depth_surge > 0.0
    {
        let surge = nod.pending_depth_surge;
        nod.pending_depth_surge = 0.0;
        conditioning.trance_depth = (conditioning.trance_depth + surge).clamp(0.0, 1.0);
        conditioning.shader_depth = (conditioning.shader_depth + surge * 0.85).clamp(0.0, 1.0);
    }
    if let Some(mic) = mic_breath.as_deref() {
        conditioning.apply_mic_breath(dt, mic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_boundaries_interpolate_smoothly_without_jumps() {
        for end_behavior in [EndBehavior::Aftercare, EndBehavior::SleepFade] {
            let mut prev = evaluate_phase_targets(0.0, end_behavior);
            assert_eq!(prev.phase, ConditioningPhase::Induction);

            for step in 1..=200 {
                let p = step as f32 / 200.0;
                let cur = evaluate_phase_targets(p, end_behavior);

                // Verify exact macro-phase boundaries (0–20%, 20–65%, 65–90%, 90–100%).
                let expected_phase = if p < 0.20 {
                    ConditioningPhase::Induction
                } else if p < 0.65 {
                    ConditioningPhase::Deepening
                } else if p < 0.90 {
                    ConditioningPhase::Peak
                } else {
                    ConditioningPhase::Transition
                };
                assert_eq!(cur.phase, expected_phase, "wrong phase at p={p}");

                // Verify smooth continuity across every 0.5% step (no abrupt boundary jumps).
                assert!(
                    (cur.shader_depth - prev.shader_depth).abs() < 0.06,
                    "abrupt shader_depth jump at p={p}: {} -> {}",
                    prev.shader_depth,
                    cur.shader_depth
                );
                assert!(
                    (cur.lighting_warmth - prev.lighting_warmth).abs() < 0.06,
                    "abrupt lighting_warmth jump at p={p}: {} -> {}",
                    prev.lighting_warmth,
                    cur.lighting_warmth
                );
                assert!(
                    (cur.breathing_pacer_hz - prev.breathing_pacer_hz).abs() < 0.01,
                    "abrupt breathing_pacer_hz jump at p={p}"
                );
                // Breathing pacer stays strictly slow and PSE-safe (< 0.20 Hz).
                assert!(cur.breathing_pacer_hz > 0.05 && cur.breathing_pacer_hz < 0.20);
                prev = cur;
            }

            // Aftercare transition warms lighting strongly; SleepFade cools & slows calmly.
            let final_t = evaluate_phase_targets(1.0, end_behavior);
            match end_behavior {
                EndBehavior::Aftercare => assert!(final_t.lighting_warmth > 0.85),
                EndBehavior::SleepFade => {
                    assert!(final_t.shader_depth < 0.20);
                    assert!(final_t.breathing_pacer_hz < 0.075);
                }
            }
        }
    }

    #[test]
    fn sixty_seconds_still_and_focused_raises_trance_depth_and_declutters_hud() {
        let mut state = ConditioningState::default();
        let cfg = PacingConfig::default();
        let calm_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 3.5,
            stillness_metric: 0.96,
            controllers_idle: true,
            ..Default::default()
        };
        let audio = AudioTelemetry {
            vocal_energy: 0.45,
            voice_active: true,
            ..Default::default()
        };

        let initial_depth = state.trance_depth;
        let initial_shader_depth = state.shader_depth;
        let initial_hud_opacity = state.telemetry_hud_opacity;
        let initial_resistance = state.diegetic_resistance;

        // Simulate 60 seconds of calm focused stillness (600 frames @ 100ms).
        for step in 0..600 {
            let p = (step as f32 / 600.0) * 0.50; // progresses through Induction into Deepening
            state.step(0.1, Some(p), &calm_xr, &audio, EndBehavior::Aftercare, &cfg);
        }

        assert!(
            state.trance_depth > initial_depth + 0.70,
            "60s calm stillness must strongly raise trance_depth, got {}",
            state.trance_depth
        );
        assert!(
            state.shader_depth > initial_shader_depth + 0.35,
            "60s calm stillness must deepen shader layering, got {}",
            state.shader_depth
        );
        assert!(
            state.telemetry_hud_opacity < 0.25
                && state.telemetry_hud_opacity < initial_hud_opacity - 0.65,
            "60s calm stillness must visibly declutter telemetry HUD, got {}",
            state.telemetry_hud_opacity
        );
        assert!(
            state.diegetic_resistance < initial_resistance - 0.55,
            "passive surrender must steadily drain diegetic_resistance, got {}",
            state.diegetic_resistance
        );
        assert!((state.focused_still_secs - 60.0).abs() < 0.2);
    }

    #[test]
    fn looking_away_or_jitter_eases_trance_depth_and_reset_restores_defaults() {
        let mut state = ConditioningState::default();
        let cfg = PacingConfig::default();
        let calm_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 2.0,
            stillness_metric: 0.98,
            controllers_idle: true,
            ..Default::default()
        };
        let restless_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 48.0, // looking away > 32°
            stillness_metric: 0.10,
            controllers_idle: false,
            ..Default::default()
        };
        let audio = AudioTelemetry::default();

        // Deepen for 30 seconds.
        for _ in 0..300 {
            state.step(
                0.1,
                Some(0.35),
                &calm_xr,
                &audio,
                EndBehavior::Aftercare,
                &cfg,
            );
        }
        let peak_depth = state.trance_depth;
        let low_hud = state.telemetry_hud_opacity;
        assert!(peak_depth > 0.35);

        // Look away & fidget for 15 seconds -> trance_depth gently eases down & HUD reappears.
        for _ in 0..150 {
            state.step(
                0.1,
                Some(0.40),
                &restless_xr,
                &audio,
                EndBehavior::Aftercare,
                &cfg,
            );
        }
        assert!(state.trance_depth < peak_depth - 0.15);
        assert!(state.telemetry_hud_opacity > low_hud + 0.10);

        // Clean reset on new session start.
        state.reset();
        assert_eq!(state.trance_depth, 0.0);
        assert_eq!(state.diegetic_resistance, 1.0);
        assert_eq!(state.normalized_progress, 0.0);
        assert_eq!(state.phase, ConditioningPhase::Induction);
        assert!(state.telemetry_hud_opacity > 0.90);
    }

    #[test]
    fn mic_breath_phase_blends_smoothly_and_falls_back_to_timed_pacing() {
        let mut state = ConditioningState::default();
        let cfg = PacingConfig::default();
        let xr = XrTelemetry::default();
        let audio = AudioTelemetry::default();

        // Active valid microphone exhalation crest (`breath_phase = 0.92`, `confidence = 1.0`).
        let mic_valid = MicBreathTelemetry {
            stream_open: true,
            signal_valid: true,
            breath_phase: 0.92,
            confidence: 1.0,
            estimated_bpm: 6.0,
            last_error: None,
        };
        for _ in 0..40 {
            state.step(0.1, Some(0.25), &xr, &audio, EndBehavior::Aftercare, &cfg);
            state.apply_mic_breath(0.1, &mic_valid);
        }
        assert!(
            state.mic_breath_sync_blend > 0.90,
            "blend should engage smoothly when mic signal is valid"
        );
        assert!(
            (state.breath_phase - 0.92).abs() < 0.12
                && (state.breathing_pacer_value - state.breath_phase).abs() < 1e-5,
            "breath_phase ({}) should synchronize with mic exhalation crest",
            state.breath_phase
        );

        // Drop mic signal (quiet/noisy fallback) -> blend decays smoothly back to timed pacer.
        let mic_fallback = MicBreathTelemetry {
            stream_open: true,
            signal_valid: false,
            breath_phase: 0.0,
            confidence: 0.0,
            estimated_bpm: 0.0,
            last_error: None,
        };
        for _ in 0..40 {
            state.step(0.1, Some(0.26), &xr, &audio, EndBehavior::Aftercare, &cfg);
            state.apply_mic_breath(0.1, &mic_fallback);
        }
        assert!(
            state.mic_breath_sync_blend < 0.05,
            "mic fallback should smoothly return blend toward 0.0; got {}",
            state.mic_breath_sync_blend
        );
    }

    #[test]
    fn open_ended_mode_progresses_into_peak_and_holds_indefinitely() {
        let mut state = ConditioningState {
            open_ended_mode: true,
            ..Default::default()
        };
        let cfg = PacingConfig::default();
        let xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 2.0,
            stillness_metric: 0.96,
            controllers_idle: true,
            ..Default::default()
        };
        let audio = AudioTelemetry::default();

        // Advance past FALLBACK_ARC_DURATION_SECS (600s -> 900s = 9000 * 0.1s).
        for _ in 0..9000 {
            state.step(0.1, Some(0.99), &xr, &audio, EndBehavior::SleepFade, &cfg);
        }
        assert!(state.session_elapsed_secs >= 899.0);
        assert_eq!(state.phase, ConditioningPhase::Peak);
        assert!(
            (state.normalized_progress - OPEN_ENDED_PEAK_PROGRESS_CAP).abs() < 1e-4,
            "Open-Ended mode must stay capped in Peak ({OPEN_ENDED_PEAK_PROGRESS_CAP}), got {}",
            state.normalized_progress
        );
        assert!(state.trance_depth > 0.80);
    }
}
