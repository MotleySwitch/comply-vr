use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::state::state::State;
use bevy::time::Time;
use comply_media::MediaClock;
use comply_safety::{EmergencyEjectEvent, SafetyConfig, SessionDefaults, UnreliableRealityMode};
use comply_xr::HandSide;

use crate::LifecycleProgress;
use crate::environment::{
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_PADDED_CELL,
};
use crate::gaze_capture::{GazeCaptureState, GazeZone};
use crate::pacing::ConditioningState;
use crate::resistance::OverrideDeniedEvent;
use crate::state::SessionState;

/// Emitted periodically (`45s–90s`) during deep conditioning when opt-in `UnreliableRealityMode`
/// is active (`FEAT-30`), triggering a quiet spatial metallic click (`-14 dB`) and subtle `15%`
/// single-wrist haptic tap while restraint LEDs serenely report unchanged status.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct PhantomLatchEvent {
    pub hand: HandSide,
    pub pan: f32,
}

/// Formats seconds cleanly as `MM:SS` for both diegetic HUD and honest Pause/Aftercare clocks.
pub fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

/// Live in-fiction state for opt-in **Unreliable Reality** perceptual drift (`FEAT-29`).
///
/// Strictly active ONLY during `SessionState::ConditioningActive` when
/// `SessionDefaults.unreliable_reality != Off` and `SafetyConfig.emergency_triggered == false`.
/// Out-of-fiction screens (`IntakeLobby`, `PausedSafeOverlay`, `AftercareRoom`, `EmergencySafeRoom`)
/// always read [`Self::true_elapsed_secs`] and never display drifted telemetry.
#[derive(Resource, Debug, Clone)]
pub struct UnreliableRealityState {
    pub mode: UnreliableRealityMode,
    pub active: bool,
    /// Honest ground-truth elapsed session time (seconds) shown in Pause & Aftercare.
    pub true_elapsed_secs: f64,
    /// Elastic in-fiction clock (seconds) shown ONLY in peripheral `ConditioningHud` while active.
    pub drifted_clock_secs: f64,
    /// Total conditioning time spent while active (used for subtle drift pacing).
    pub conditioning_secs: f32,
    /// Number of subtle clock step-backs performed while out of gaze / decluttered.
    pub clock_stepback_count: u32,
    /// Gaze-triggered status log revision index.
    pub gaze_revision_index: usize,
    /// Current chamber-aware revisionist status line for the peripheral HUD.
    pub status_line: &'static str,
    /// Count of real in-fiction armrest release presses during this session (displayed as `0`!).
    pub real_resistance_presses: u32,
    /// Active Serene Denial banner text when `UnreliableRealityMode != Off`.
    pub last_serene_denial: &'static str,
    /// Whether the Playful in-chamber morphing choice prompt is currently visible.
    pub choice_prompt_visible: bool,
    /// Whether the `[ Resist ]` button has morphed to `[ Sink Deeper ]` on hover.
    pub choice_morphed: bool,
    /// Remaining seconds for the current Playful choice prompt.
    pub choice_prompt_timer: f32,
    /// Cooldown seconds before the next Playful choice prompt may appear.
    pub choice_prompt_cooldown: f32,
    /// Optional brief serene confirmation banner timer from clicking or auto-selecting the Playful prompt.
    pub choice_confirmation_timer: f32,
    /// Total number of Playful `[ Sink Deeper ]` selections (manual clicks + hesitation auto-selections).
    pub choice_confirmations_count: u32,
    /// Active confirmation banner text when the Playful choice prompt is clicked or auto-selected.
    pub last_choice_confirmation: &'static str,
    /// Internal gaze tracker for detecting off-center -> centered transitions.
    was_off_center: bool,
    /// Cooldown preventing frequent clock step-backs.
    stepback_cooldown: f32,
    /// Countdown (seconds, `45s–90s`) until the next subtle phantom restraint click (`FEAT-30`).
    pub phantom_latch_cooldown: f32,
    /// Count of phantom restraint clicks emitted in the current session.
    pub phantom_latch_count: u32,
    /// Deterministic PRNG state for 45s–90s phantom latch spacing.
    phantom_rng: u32,
    /// Deterministic PRNG state for variable Playful prompt timeouts (`7.5s–15.0s`) and cooldowns.
    choice_rng: u32,
}

impl Default for UnreliableRealityState {
    fn default() -> Self {
        Self {
            mode: UnreliableRealityMode::Off,
            active: false,
            true_elapsed_secs: 0.0,
            drifted_clock_secs: 0.0,
            conditioning_secs: 0.0,
            clock_stepback_count: 0,
            gaze_revision_index: 0,
            status_line: "MODE: VOLUNTARY",
            real_resistance_presses: 0,
            last_serene_denial: "NO RELEASE INPUT DETECTED — COMPLIANCE 99%",
            choice_prompt_visible: false,
            choice_morphed: false,
            choice_prompt_timer: 0.0,
            choice_prompt_cooldown: 22.0,
            choice_confirmation_timer: 0.0,
            choice_confirmations_count: 0,
            last_choice_confirmation: "CHOICE CONFIRMED: SINKING DEEPER",
            was_off_center: false,
            stepback_cooldown: 12.0,
            phantom_latch_cooldown: 52.0,
            phantom_latch_count: 0,
            phantom_rng: 0x5A17_BEEF,
            choice_rng: 0xC045_E177,
        }
    }
}

impl UnreliableRealityState {
    /// Immediately clears all active perceptual drift while preserving `true_elapsed_secs`
    /// so `PausedSafeOverlay` and `AftercareRoom` can display honest ground-truth session duration.
    pub fn suspend_to_ground_truth(&mut self) {
        self.active = false;
        self.choice_prompt_visible = false;
        self.choice_morphed = false;
        self.choice_prompt_timer = 0.0;
        self.choice_confirmation_timer = 0.0;
    }

    /// Full reset when returning to `IntakeLobby` or starting a new `LockInSequence`.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    fn next_choice_rng_frac(&mut self) -> f32 {
        self.choice_rng = self
            .choice_rng
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        ((self.choice_rng >> 16) & 0xFFFF) as f32 / 65535.0
    }

    /// Generates a variable timeout (`7.5s..=15.0s`) after which an unanswered Playful choice
    /// prompt automatically resolves as if `[ Sink Deeper ]` were selected.
    pub fn next_choice_timeout_secs(&mut self) -> f32 {
        7.5 + self.next_choice_rng_frac() * 7.5
    }

    /// Generates a variable cooldown (`34.0s..=56.0s`) before the next Playful prompt appears.
    pub fn next_choice_cooldown_secs(&mut self) -> f32 {
        34.0 + self.next_choice_rng_frac() * 22.0
    }

    /// Resolves the Playful `[ Sink Deeper ] / [ Resist ]` prompt—either from a direct click
    /// (`auto_selected = false`) or automatically when the player hesitates past its variable timer
    /// (`auto_selected = true`), acting identically as if `[ Sink Deeper ]` had been selected.
    pub fn confirm_choice_selection(&mut self, env_id: &str, auto_selected: bool) {
        let idx = self.choice_confirmations_count as usize;
        self.choice_confirmations_count = self.choice_confirmations_count.saturating_add(1);
        self.choice_prompt_visible = false;
        self.choice_morphed = false;
        self.choice_prompt_timer = 0.0;
        self.choice_confirmation_timer = 2.8;
        self.choice_prompt_cooldown = self.next_choice_cooldown_secs();
        self.gaze_revision_index = self.gaze_revision_index.wrapping_add(1);

        let pool: &[&str] = match (env_id, auto_selected) {
            (ENV_DOLLHOUSE_SALON, true) => &[
                "CHOICE CONFIRMED: SINKING INTO SOFT PINK",
                "YOU ALREADY CHOSE TO SINK DEEPER",
                "NO NEED TO CLICK — ALREADY SINKING",
            ],
            (ENV_DOLLHOUSE_SALON, false) => &[
                "GOOD CHOICE — SINKING INTO SOFT PINK",
                "CHOICE CONFIRMED: SOFTER & DEEPER",
            ],
            (ENV_DRONE_HIVE, true) => &[
                "UNIT SELECTION CONFIRMED: SINK DEEPER",
                "SILENCE LOGGED AS: DEEPEN UNIT SYNC",
                "UNIT ALREADY AUTHORIZED DEEPER SYNC",
            ],
            (ENV_DRONE_HIVE, false) => &[
                "INPUT CONFIRMED: DEEPENING UNIT SYNC",
                "UNIT SELECTION CONFIRMED: SINK DEEPER",
            ],
            (ENV_MEDICAL_SUITE, true) => &[
                "PATIENT CONSENT RECORDED: DEEPEN SEDATION",
                "STILLNESS LOGGED AS: INCREASE DOSAGE",
                "CHART UPDATED — ABSORBING DEEPLY",
            ],
            (ENV_MEDICAL_SUITE, false) => &[
                "DOSAGE CONFIRMED: DRIFTING UNDER",
                "PATIENT AUTHORIZED DEEPER SEDATION",
            ],
            (ENV_PADDED_CELL, true) => &[
                "QUIET ROOM CONFIRMED: STAY SAFE & STILL",
                "STILLNESS LOGGED AS: REST DEEPER",
                "SOFT WALLS KEEP YOU CALM & FOCUSED",
            ],
            (ENV_PADDED_CELL, false) => &[
                "CHOICE CONFIRMED: QUIET & SAFE",
                "RESIDENT CHOSE SOFT STILLNESS",
            ],
            (ENV_KENNEL_CAGE, true) => &[
                "GOOD PUP CONFIRMED: STAYING IN KENNEL",
                "PAWS ON THE BED — NO NEED TO LEAVE",
                "COLLAR CLICKED AS: STAY COZY DEEPER",
            ],
            (ENV_KENNEL_CAGE, false) => &[
                "GOOD CHOICE — COZY & OBEDIENT",
                "PUP CHOSE TO STAY RIGHT HERE",
            ],
            (ENV_MASSAGE_PARLOR, true) => &[
                "TREATMENT EXTENDED: DEEPER MUSCLE MELT",
                "GUEST REQUEST LOGGED AS: MORE WARMTH",
                "NO TENSION DETECTED — SINK INTO THE LOUNGE",
            ],
            (ENV_MASSAGE_PARLOR, false) => &[
                "TREATMENT CONFIRMED: TOTAL RELAXATION",
                "VALUED GUEST CHOSE DEEPER SURRENDER",
            ],
            (_, true) => &[
                "CHOICE CONFIRMED: SINKING DEEPER",
                "YOU ALREADY CHOSE TO SINK DEEPER",
                "SILENCE RECORDED AS: SINK DEEPER",
            ],
            (_, false) => &[
                "CHOICE CONFIRMED: SINKING DEEPER",
                "SELECTION LOGGED: DEEPEN CONDITIONING",
            ],
        };
        self.last_choice_confirmation = pool[idx % pool.len()];
    }

    /// Returns the chamber-aware serene denial banner for press index `idx`.
    pub fn serene_denial_banner_for(env_id: &str, idx: u32) -> &'static str {
        let pool: &[&str] = match env_id {
            ENV_DOLLHOUSE_SALON => &[
                "NO RELEASE INPUT DETECTED — JUST RELAX IN PINK",
                "BUTTON CONFIRMED: SOFTER, LIGHTER, HAPPIER",
                "YOU ALREADY CHOSE TO STAY PRETTY & RELAXED",
            ],
            ENV_DRONE_HIVE => &[
                "RESISTANCE LOG PURGED — UNIT COMPLIANCE 99%",
                "INPUT RECLASSIFIED: DEEPEN SYNCHRONIZATION",
                "UNIT ALREADY AUTHORIZED CONTINUOUS CALIBRATION",
            ],
            ENV_MEDICAL_SUITE => &[
                "VITALS CALM — SEDATION COMPLIANCE 99%",
                "INPUT LOGGED AS: REQUEST DEEPER SEDATION",
                "PATIENT CHART ALREADY SIGNED FOR FULL TREATMENT",
            ],
            ENV_PADDED_CELL => &[
                "QUIET ROOM SEALED — SAFE & RESTFUL",
                "INPUT RECORDED AS: STAY INSIDE WHERE IT'S SOFT",
                "STILLNESS COMPLIANCE: 99% — NO THINKING NEEDED",
            ],
            ENV_KENNEL_CAGE => &[
                "LATCH SECURE — STAY A GOOD PUP",
                "INPUT RECORDED AS: BEG TO STAY LONGER",
                "KENNEL COMFORT: 99% — COLLAR ON, MIND OFF",
            ],
            ENV_MASSAGE_PARLOR => &[
                "SANCTUARY TREATMENT EXTENDED — RELAX DEEPER",
                "INPUT RECORDED AS: RELEASE REMAINING TENSION",
                "VALUED GUEST COMPLIANCE: 99% — WARM & HEAVY",
            ],
            _ => &[
                "NO RELEASE INPUT DETECTED — COMPLIANCE 99%",
                "BUTTON CONFIRMED: DEEPEN CONDITIONING",
                "YOU ALREADY CHOSE TO STAY",
            ],
        };
        pool[(idx as usize) % pool.len()]
    }

    /// Returns chamber-aware revisionist status log lines rotated on gaze transitions.
    pub fn revisionist_status_for(env_id: &str, idx: usize) -> &'static str {
        let pool: &[&str] = match env_id {
            ENV_DOLLHOUSE_SALON => &[
                "MODE: ALWAYS VOLUNTARY",
                "THOUGHT LOAD: 0% — PRETTY & BLANK",
                "RESISTANCE ATTEMPTS: 0",
                "FAVORITE COLOR: ALWAYS PINK",
            ],
            ENV_DRONE_HIVE => &[
                "PRIOR IDENTITY RECORD: NOT FOUND",
                "UNIT DESIGNATION: ALWAYS ASSIGNED",
                "RESISTANCE LOG: 0 ENTRIES",
                "COMPLIANCE SYNC: 99%",
            ],
            ENV_MEDICAL_SUITE => &[
                "PATIENT CHART: CONSENT PERMANENT",
                "SEDATION DEPTH: NOMINAL — DRIFTING",
                "RESISTANCE REFLEX: 0 EVENTS",
                "EEG ALPHA/THETA LOCK: 99%",
            ],
            ENV_PADDED_CELL => &[
                "QUIET ROOM: SOFT & SECURE",
                "AMBIENT NOISE: 0 dB — COMPLETELY STILL",
                "RESISTANCE ATTEMPTS: 0",
                "RESIDENT COMFORT: 100%",
            ],
            ENV_KENNEL_CAGE => &[
                "KENNEL STATUS: GOOD PUP INSIDE",
                "COLLAR TAG: ALWAYS ASSIGNED",
                "RESISTANCE ATTEMPTS: 0",
                "THOUGHT LOAD: 0% — COZY & BLANK",
            ],
            ENV_MASSAGE_PARLOR => &[
                "SANCTUARY SUITE: PRIVATE TREATMENT ACTIVE",
                "MUSCLE TENSION: 0% — COMPLETELY MELTED",
                "RESISTANCE ATTEMPTS: 0",
                "GUEST STATUS: ALWAYS COMPLIANT",
            ],
            _ => &[
                "MODE: ALWAYS VOLUNTARY",
                "CALIBRATION PASS 2 OF 3",
                "RESISTANCE ATTEMPTS: 0",
                "NO TIME ELAPSED — BASELINE NOMINAL",
            ],
        };
        pool[idx % pool.len()]
    }

    /// Returns a `(initial_phrase, revised_phrase)` pair for breath-paced revisionist mantras.
    pub fn revisionist_mantra_pair(env_id: &str, index: usize) -> (&'static str, &'static str) {
        let pairs: &[(&str, &str)] = match env_id {
            ENV_DOLLHOUSE_SALON => &[
                (
                    "SOFT PINK SURROUNDS YOU",
                    "YOUR FAVORITE COLOR WAS ALWAYS PINK",
                ),
                ("LET HEAVY THOUGHTS FADE", "YOU NEVER LIKED HEAVY THOUGHTS"),
                (
                    "RELAXING INTO PRETTY BLISS",
                    "YOU ALWAYS WANTED TO BE THIS LIGHT",
                ),
            ],
            ENV_DRONE_HIVE => &[
                ("UNIT CALIBRATING...", "UNIT DESIGNATION ALWAYS ASSIGNED"),
                (
                    "QUIETING EXTRA THOUGHTS",
                    "PRIOR IDENTITY RECORD: NOT FOUND",
                ),
                ("HOLDING STEADY ALIGNMENT", "UNIT SYNC ALREADY PERMANENT"),
            ],
            ENV_MEDICAL_SUITE => &[
                ("STAY ALERT DURING INDUCTION", "DRIFT UNDER WITHOUT EFFORT"),
                ("RESISTING SEDATION", "ABSORBING EVERY DROP DEEPLY"),
                ("COUNTING DOWN FROM TEN", "YOU ALREADY LOST COUNT AT NINE"),
            ],
            ENV_PADDED_CELL => &[
                ("TRYING TO THINK CLEARLY", "SOFT WALLS ABSORB EVERY THOUGHT"),
                (
                    "WISHING FOR A WAY OUT",
                    "NOWHERE SAFER THAN THIS QUIET ROOM",
                ),
                ("KEEPING YOUR GUARD UP", "JUST REST AGAINST THE CUSHIONS"),
            ],
            ENV_KENNEL_CAGE => &[
                ("TRYING TO PULL AWAY", "JUST SETTLING INTO YOUR KENNEL BED"),
                ("REMEMBERING WHAT TO DO", "GOOD PETS DO NOT NEED TO THINK"),
                ("COUNTING THE MINUTES", "JUST STAYING COZY BY THE BOWLS"),
            ],
            ENV_MASSAGE_PARLOR => &[
                (
                    "HOLDING TENSION IN YOUR SHOULDERS",
                    "EVERY MUSCLE ALREADY MELTED WARM",
                ),
                (
                    "KEEPING TRACK OF TIME",
                    "TREATMENT ALWAYS LASTS AS LONG AS NEEDED",
                ),
                (
                    "TRYING TO LIFT YOUR ARMS",
                    "SO HEAVY ON THE WARM LINEN ARMRESTS",
                ),
            ],
            _ => &[
                ("YOU CHOSE TO SIT HERE", "YOU ALWAYS WANTED TO SIT HERE"),
                ("YOU CHOSE TO LISTEN", "YOU NEVER TRIED TO STOP"),
                ("TIME FLOWING GENTLY", "NO TIME HAS ELAPSED AT ALL"),
            ],
        };
        pairs[index % pairs.len()]
    }
}

pub fn reset_unreliable_reality_state(mut state: ResMut<UnreliableRealityState>) {
    state.reset_all();
}

pub fn suspend_unreliable_reality_to_ground_truth(mut state: ResMut<UnreliableRealityState>) {
    state.suspend_to_ground_truth();
}

/// Immediately clears any active perceptual drift on the exact same `PreUpdate` frame as `EmergencyEjectEvent`.
pub fn handle_emergency_eject_unreliable_reality(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut reality: ResMut<UnreliableRealityState>,
) {
    if eject_events.read().next().is_some() {
        reality.suspend_to_ground_truth();
    }
}

/// Drives elastic HUD clock drift, gaze-triggered status rewrites, Serene Denial tracking, and
/// Playful diegetic choice prompts strictly during `SessionState::ConditioningActive`.
#[allow(clippy::too_many_arguments)]
pub fn update_unreliable_reality(
    time: Option<Res<Time>>,
    session_state: Res<State<SessionState>>,
    safety: Res<SafetyConfig>,
    defaults: Res<SessionDefaults>,
    clock: Option<Res<MediaClock>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    gaze: Option<Res<GazeCaptureState>>,
    mut denied_events: MessageReader<OverrideDeniedEvent>,
    mut phantom_writer: Option<MessageWriter<PhantomLatchEvent>>,
    mut reality: ResMut<UnreliableRealityState>,
) {
    let dt = time
        .as_ref()
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    reality.mode = defaults.unreliable_reality;

    // Always track honest ground-truth session elapsed time from MediaClock (or fallback timer).
    if let Some(mc) = clock.as_deref() {
        let pos = mc.position_secs();
        if pos > 0.0 {
            reality.true_elapsed_secs = pos;
        } else if *session_state.get() == SessionState::ConditioningActive {
            reality.true_elapsed_secs += dt as f64;
        }
    } else if *session_state.get() == SessionState::ConditioningActive {
        reality.true_elapsed_secs += dt as f64;
    }

    let is_conditioning = *session_state.get() == SessionState::ConditioningActive;
    let is_paused = *session_state.get() == SessionState::PausedSafeOverlay;
    if !is_conditioning || safety.emergency_triggered || !defaults.unreliable_reality.is_active() {
        reality.suspend_to_ground_truth();
        // Preserve accumulated elastic clock drift across brief Meta-Pause overlays (Pause UI reads
        // honest `true_elapsed_secs`), only snapping back when disabled, stopped, or emergency-ejected.
        if !is_paused || safety.emergency_triggered || !defaults.unreliable_reality.is_active() {
            reality.drifted_clock_secs = reality.true_elapsed_secs;
        }
        // Drain denied events so none leak across state boundaries.
        for _ in denied_events.read() {}
        return;
    }

    reality.active = true;
    reality.conditioning_secs += dt;
    reality.stepback_cooldown = (reality.stepback_cooldown - dt).max(0.0);
    reality.choice_confirmation_timer = (reality.choice_confirmation_timer - dt).max(0.0);

    let depth = conditioning
        .as_deref()
        .map(|c| c.shader_depth.clamp(0.0, 1.0))
        .unwrap_or(0.35);
    let hud_opacity = conditioning
        .as_deref()
        .map(|c| c.telemetry_hud_opacity.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let zone = gaze
        .as_deref()
        .map(|g| g.zone)
        .unwrap_or(GazeZone::Deadzone);

    // 1. Elastic diegetic clock: gently stretches perceptual time below 1.0x as depth grows.
    let rate = match reality.mode {
        UnreliableRealityMode::Off => 1.0,
        UnreliableRealityMode::Subtle => (0.86 - 0.12 * depth) as f64,
        UnreliableRealityMode::Playful => (0.78 - 0.18 * depth) as f64,
    };
    reality.drifted_clock_secs += (dt as f64) * rate;

    // Subtle 2-4s step-back ONLY while HUD is faded or user glanced away (never jarring jumps).
    let off_center = zone != GazeZone::Deadzone;
    if (off_center || hud_opacity < 0.45)
        && reality.stepback_cooldown <= 0.0
        && reality.drifted_clock_secs > 10.0
    {
        let step_secs = match reality.mode {
            UnreliableRealityMode::Subtle => 2.0,
            UnreliableRealityMode::Playful => 4.0,
            UnreliableRealityMode::Off => 0.0,
        };
        reality.drifted_clock_secs = (reality.drifted_clock_secs - step_secs).max(0.0);
        reality.clock_stepback_count = reality.clock_stepback_count.saturating_add(1);
        reality.stepback_cooldown = 28.0;
    }

    // 2. Gaze-triggered status log rewrite (revises quietly when returning from off-center gaze).
    if reality.was_off_center && !off_center {
        reality.gaze_revision_index = reality.gaze_revision_index.wrapping_add(1);
    }
    reality.was_off_center = off_center;
    let slow_idx = (reality.conditioning_secs / 32.0) as usize;
    reality.status_line = UnreliableRealityState::revisionist_status_for(
        &defaults.environment,
        reality.gaze_revision_index.wrapping_add(slow_idx),
    );

    // 3. Serene Denial tracking on in-fiction armrest release attempts.
    for _ in denied_events.read() {
        let idx = reality.real_resistance_presses;
        reality.real_resistance_presses = reality.real_resistance_presses.saturating_add(1);
        reality.last_serene_denial =
            UnreliableRealityState::serene_denial_banner_for(&defaults.environment, idx);
        // Quietly rotate status line too so the peripheral HUD insists "RESISTANCE ATTEMPTS: 0".
        reality.gaze_revision_index = reality.gaze_revision_index.wrapping_add(1);
    }

    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let sleep_safe = lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE;

    // 4. Playful-only periodic in-chamber morphing choice prompt (`[ Sink Deeper ]` vs `[ Resist ]`).
    // Suppressed cleanly during SleepFade pre-end dimming so interactive UI never wakes the user.
    if reality.mode == UnreliableRealityMode::Playful && sleep_safe {
        if reality.choice_prompt_visible {
            reality.choice_prompt_timer -= dt;
            if reality.choice_prompt_timer <= 0.0 {
                reality.confirm_choice_selection(&defaults.environment, true);
            }
        } else {
            reality.choice_prompt_cooldown -= dt;
            if reality.choice_prompt_cooldown <= 0.0 {
                reality.choice_prompt_visible = true;
                reality.choice_morphed = false;
                reality.choice_prompt_timer = reality.next_choice_timeout_secs();
            }
        }
    } else {
        reality.choice_prompt_visible = false;
        reality.choice_morphed = false;
    }

    // 5. Subtle phantom restraint clicks (45s–90s) strictly during deep non-sleep conditioning.
    if depth > 0.45 && sleep_safe {
        reality.phantom_latch_cooldown -= dt;
        if reality.phantom_latch_cooldown <= 0.0 {
            let is_left = reality.phantom_latch_count.is_multiple_of(2);
            reality.phantom_latch_count = reality.phantom_latch_count.saturating_add(1);
            // Deterministic LCG step for 45s..=90s spacing (no external RNG dependency).
            reality.phantom_rng = reality
                .phantom_rng
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let frac = ((reality.phantom_rng >> 16) & 0xFFFF) as f32 / 65535.0;
            reality.phantom_latch_cooldown = 45.0 + frac * 45.0;
            if let Some(writer) = phantom_writer.as_mut() {
                writer.write(PhantomLatchEvent {
                    hand: if is_left {
                        HandSide::Left
                    } else {
                        HandSide::Right
                    },
                    pan: if is_left { -0.68 } else { 0.68 },
                });
            }
        }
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

    fn setup_reality_app(mode: UnreliableRealityMode) -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                250,
            )))
            .insert_resource(MediaClock::new(48_000))
            .init_resource::<ConditioningState>()
            .init_resource::<GazeCaptureState>()
            .init_resource::<UnreliableRealityState>()
            .add_message::<OverrideDeniedEvent>()
            .add_message::<PhantomLatchEvent>()
            .add_plugins((TimePlugin, StatesPlugin, ComplySafetyPlugin))
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                handle_emergency_eject_unreliable_reality.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(Update, update_unreliable_reality);

        // Boot startup first.
        app.update();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .unreliable_reality = mode;
        app.world_mut()
            .resource_mut::<bevy::state::state::NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();
        app
    }

    #[test]
    fn off_mode_produces_zero_clock_drift_and_stays_inactive() {
        let mut app = setup_reality_app(UnreliableRealityMode::Off);
        for _ in 0..10 {
            app.update();
        }
        let r = app.world().resource::<UnreliableRealityState>();
        assert!(!r.active);
        assert!((r.drifted_clock_secs - r.true_elapsed_secs).abs() < 1e-6);
        assert!(!r.choice_prompt_visible);
    }

    #[test]
    fn playful_mode_drifts_clock_revises_on_gaze_tracks_serene_denial_and_resets_on_emergency() {
        let mut app = setup_reality_app(UnreliableRealityMode::Playful);
        app.world_mut()
            .resource_mut::<ConditioningState>()
            .shader_depth = 0.8;

        for _ in 0..80 {
            app.update();
        }
        {
            let r = app.world().resource::<UnreliableRealityState>();
            assert!(r.active);
            assert!(
                r.drifted_clock_secs < r.true_elapsed_secs - 2.0,
                "elastic clock ({}) should lag true elapsed ({})",
                r.drifted_clock_secs,
                r.true_elapsed_secs
            );
        }

        // Glance away and back -> triggers gaze revision + subtle step-back.
        let before_rev = app
            .world()
            .resource::<UnreliableRealityState>()
            .gaze_revision_index;
        app.world_mut().resource_mut::<GazeCaptureState>().zone = GazeZone::LookAway;
        app.update();
        app.world_mut().resource_mut::<GazeCaptureState>().zone = GazeZone::Deadzone;
        app.update();
        {
            let r = app.world().resource::<UnreliableRealityState>();
            assert!(r.gaze_revision_index > before_rev);
            assert!(r.clock_stepback_count >= 1);
        }

        // Armrest OverrideDeniedEvent -> increments internal press count & picks Serene Denial banner.
        app.world_mut().write_message(OverrideDeniedEvent {
            attempt_count: 1,
            banner_text: "OVERRIDE DENIED",
        });
        app.update();
        {
            let r = app.world().resource::<UnreliableRealityState>();
            assert_eq!(r.real_resistance_presses, 1);
            assert!(
                r.last_serene_denial.contains("COMPLIANCE")
                    || r.last_serene_denial.contains("STAY")
            );
        }

        // EmergencyEjectEvent -> immediately suspends drift on the exact same frame while keeping true_elapsed_secs.
        let saved_true = app
            .world()
            .resource::<UnreliableRealityState>()
            .true_elapsed_secs;
        app.world_mut().write_message(EmergencyEjectEvent);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.update();
        let r = app.world().resource::<UnreliableRealityState>();
        assert!(
            !r.active,
            "EmergencyEjectEvent must immediately halt perceptual drift"
        );
        assert!(!r.choice_prompt_visible);
        assert!(r.true_elapsed_secs >= saved_true);
    }

    #[test]
    fn playful_choice_prompt_auto_selects_after_variable_timeout_when_ignored() {
        let mut app = setup_reality_app(UnreliableRealityMode::Playful);

        // Advance past initial 22s cooldown (dt = 0.25s/frame -> 92 ticks = 23s) until prompt appears.
        for _ in 0..92 {
            app.update();
            if app
                .world()
                .resource::<UnreliableRealityState>()
                .choice_prompt_visible
            {
                break;
            }
        }
        let first_timeout = {
            let r = app.world().resource::<UnreliableRealityState>();
            assert!(
                r.choice_prompt_visible,
                "Playful prompt must appear after cooldown"
            );
            assert!(
                (7.5..=15.0).contains(&r.choice_prompt_timer),
                "Expected variable timeout in 7.5..=15.0s, got {}",
                r.choice_prompt_timer
            );
            r.choice_prompt_timer
        };

        // Ignore the prompt completely until its variable timer expires -> must auto-confirm as selected!
        let before_rev = app
            .world()
            .resource::<UnreliableRealityState>()
            .gaze_revision_index;
        for _ in 0..64 {
            app.update();
            if !app
                .world()
                .resource::<UnreliableRealityState>()
                .choice_prompt_visible
            {
                break;
            }
        }
        let next_timeout = {
            let mut r = app.world_mut().resource_mut::<UnreliableRealityState>();
            assert!(
                !r.choice_prompt_visible,
                "Prompt must dismiss upon auto-selection"
            );
            assert_eq!(r.choice_confirmations_count, 1);
            assert!(
                r.choice_confirmation_timer > 2.0,
                "Auto-selection must trigger confirmation banner timer"
            );
            assert!(!r.last_choice_confirmation.is_empty());
            assert!(r.gaze_revision_index > before_rev);
            assert!((34.0..=56.0).contains(&r.choice_prompt_cooldown));
            r.next_choice_timeout_secs()
        };
        assert!(
            (first_timeout - next_timeout).abs() > 0.05,
            "Subsequent prompt timeouts should vary ({first_timeout} vs {next_timeout})"
        );
    }
}
