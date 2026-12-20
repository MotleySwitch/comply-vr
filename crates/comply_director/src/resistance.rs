use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::math::Vec3;
use bevy::state::state::State;
use bevy::time::Time;
use comply_dsp::{ChamberSfxEvent, ChamberSfxKind};
use comply_safety::{ConditioningMode, SessionDefaults};
use comply_xr::{HandSide, XrInputSnapshot, compute_restraint_pull_tension};
use tracing::info;

use crate::elastic_restraint::ElasticRestraintState;
use crate::pacing::ConditioningState;
use crate::state::SessionState;

/// Default left/right armrest wrist-restraint anchor positions (world space, meters) if untracked.
pub const DEFAULT_LEFT_WRIST_ANCHOR: Vec3 = Vec3::new(-0.44, 0.80, -0.34);
pub const DEFAULT_RIGHT_WRIST_ANCHOR: Vec3 = Vec3::new(0.44, 0.80, -0.34);

/// Duration (seconds) the diegetic `"OVERRIDE DENIED"` banner stays illuminated.
pub const OVERRIDE_BANNER_DURATION_SECS: f32 = 3.2;

/// Minimum cooldown (seconds) between metallic restraint strain creak SFX triggers.
pub const STRAIN_SFX_COOLDOWN_SECS: f32 = 0.85;

/// Requested when the user interacts with the diegetic chamber armrest **"RELEASE / ABORT"** button.
///
/// Crucially distinct from the hardware Safeword / Meta-Safety system: pressing this button
/// is purely theatrical play inside `ActiveResistance` mode and NEVER pauses or interrupts media.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct ArmrestReleasePressedEvent;

/// Emitted whenever an `"OVERRIDE DENIED"` theatrical response fires in `ActiveResistance` mode.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverrideDeniedEvent {
    pub attempt_count: u32,
    pub banner_text: &'static str,
}

/// Emitted when a tracked controller pulls outward past its virtual wrist-restraint bounds
/// (consumed by chamber SFX now and by `comply_haptics` in FEAT-19).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct RestraintPullTensionEvent {
    pub hand: HandSide,
    /// Normalized pull tension (`0.0..=1.0`).
    pub tension: f32,
    /// `true` on the frame a new strain peak triggers a creak / haptic pulse.
    pub just_strained: bool,
}

/// Live runtime state for the playful `ActiveResistance` ("Override Denied") loop.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ActiveResistanceState {
    /// `true` only during `SessionState::ConditioningActive` when `ConditioningMode::ActiveResistance` is selected.
    pub active: bool,
    pub override_attempts: u32,
    pub banner_timer_secs: f32,
    pub banner_text: &'static str,
    /// Temporary PSE-clamped visual/light surge (`0.0..=1.0`) decaying smoothly after denial.
    pub surge_intensity: f32,
    /// Locked virtual wrist-restraint anchor for left hand (captured on entering conditioning).
    pub left_wrist_anchor: Option<Vec3>,
    /// Locked virtual wrist-restraint anchor for right hand (captured on entering conditioning).
    pub right_wrist_anchor: Option<Vec3>,
    pub left_pull_tension: f32,
    pub right_pull_tension: f32,
    pub strain_sfx_cooldown_secs: f32,
}

impl Default for ActiveResistanceState {
    fn default() -> Self {
        Self {
            active: false,
            override_attempts: 0,
            banner_timer_secs: 0.0,
            banner_text: "OVERRIDE DENIED — INCREASING CONDITIONING GAIN",
            surge_intensity: 0.0,
            left_wrist_anchor: None,
            right_wrist_anchor: None,
            left_pull_tension: 0.0,
            right_pull_tension: 0.0,
            strain_sfx_cooldown_secs: 0.0,
        }
    }
}

impl ActiveResistanceState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn banner_alpha(&self) -> f32 {
        if self.banner_timer_secs <= 0.0 {
            0.0
        } else if self.banner_timer_secs < 0.6 {
            (self.banner_timer_secs / 0.6).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    fn denial_banner_for_attempt(attempt: u32) -> &'static str {
        match attempt {
            1 => "OVERRIDE DENIED — INCREASING CONDITIONING GAIN",
            2 => "RELEASE LOCKED — SURRENDER PROTOCOL REINFORCED",
            _ => "OVERRIDE DENIED — DEEPENING NEURAL LOCK",
        }
    }
}

/// Resets [`ActiveResistanceState`] on entering a new session or returning to `IntakeLobby`.
pub fn reset_active_resistance_state(mut resistance: ResMut<ActiveResistanceState>) {
    resistance.reset();
}

/// Captures comfortable resting wrist restraint anchors upon entering `ConditioningActive`
/// (without overwriting existing anchors when resuming from `PausedSafeOverlay`).
pub fn capture_wrist_restraint_anchors(
    snapshot: Option<Res<XrInputSnapshot>>,
    mut resistance: ResMut<ActiveResistanceState>,
) {
    if resistance.left_wrist_anchor.is_some() && resistance.right_wrist_anchor.is_some() {
        return;
    }

    let (left, right) = if let Some(snap) = snapshot.as_deref() {
        let l = if snap.left.tracked {
            snap.left.local_pose.translation
        } else {
            DEFAULT_LEFT_WRIST_ANCHOR
        };
        let r = if snap.right.tracked {
            snap.right.local_pose.translation
        } else {
            DEFAULT_RIGHT_WRIST_ANCHOR
        };
        (l, r)
    } else {
        (DEFAULT_LEFT_WRIST_ANCHOR, DEFAULT_RIGHT_WRIST_ANCHOR)
    };

    resistance.left_wrist_anchor = Some(left);
    resistance.right_wrist_anchor = Some(right);
}

pub fn suspend_active_resistance_state(mut state: ResMut<ActiveResistanceState>) {
    state.active = false;
    state.banner_timer_secs = 0.0;
    state.surge_intensity = 0.0;
    state.left_pull_tension = 0.0;
    state.right_pull_tension = 0.0;
}

pub fn handle_emergency_eject_resistance(
    mut eject_events: MessageReader<comply_safety::EmergencyEjectEvent>,
    mut state: ResMut<ActiveResistanceState>,
) {
    if eject_events.read().next().is_some() {
        state.reset();
    }
}

/// Runs the playful `"OVERRIDE DENIED"` and virtual wrist-restraint pull loop during
/// `ConditioningActive` when `ConditioningMode::ActiveResistance` is selected.
///
/// Guarantees:
/// - Completely inactive in `PassiveSurrender` mode (hands rest freely, armrest hidden).
/// - Never pauses, ducks, or interrupts the user's underlying media playback.
#[allow(clippy::too_many_arguments)]
pub fn update_active_resistance(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Option<Res<comply_safety::SafetyConfig>>,
    lifecycle: Option<Res<crate::LifecycleProgress>>,
    defaults: Res<SessionDefaults>,
    snapshot: Option<Res<XrInputSnapshot>>,
    elastic: Option<Res<ElasticRestraintState>>,
    mut release_presses: MessageReader<ArmrestReleasePressedEvent>,
    mut resistance: ResMut<ActiveResistanceState>,
    mut conditioning: ResMut<ConditioningState>,
    mut denied_writer: MessageWriter<OverrideDeniedEvent>,
    mut tension_writer: MessageWriter<RestraintPullTensionEvent>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    let emergency = safety.as_deref().is_some_and(|s| s.emergency_triggered);
    let lum_scale = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let is_active = *state.get() == SessionState::ConditioningActive
        && !emergency
        && lum_scale >= crate::SLEEP_FADE_SUPPRESS_LUMINANCE
        && defaults.conditioning_mode == ConditioningMode::ActiveResistance;
    resistance.active = is_active;

    if !is_active {
        // Drain any stale button presses so they never fire retroactively upon switching modes.
        for _ in release_presses.read() {}
        resistance.banner_timer_secs = 0.0;
        resistance.surge_intensity = 0.0;
        resistance.left_pull_tension = 0.0;
        resistance.right_pull_tension = 0.0;
        return;
    }

    // 1. Decay banner timer, surge intensity, and strain SFX cooldown smoothly.
    resistance.banner_timer_secs = (resistance.banner_timer_secs - dt).max(0.0);
    resistance.strain_sfx_cooldown_secs = (resistance.strain_sfx_cooldown_secs - dt).max(0.0);
    let surge_decay = (-dt / 1.5).exp();
    resistance.surge_intensity *= surge_decay;
    if resistance.surge_intensity < 0.005 {
        resistance.surge_intensity = 0.0;
    }

    // 2. Process armrest "RELEASE / ABORT" presses -> playful "OVERRIDE DENIED" theater!
    let mut pressed = false;
    for _ in release_presses.read() {
        pressed = true;
    }
    if pressed {
        resistance.override_attempts = resistance.override_attempts.saturating_add(1);
        let banner = ActiveResistanceState::denial_banner_for_attempt(resistance.override_attempts);
        resistance.banner_text = banner;
        resistance.banner_timer_secs = OVERRIDE_BANNER_DURATION_SECS;
        resistance.surge_intensity = 1.0;

        // Accelerated drain of diegetic Resistance Bar & slight trance-depth reinforcement.
        conditioning.diegetic_resistance =
            (conditioning.diegetic_resistance - 0.14).clamp(0.0, 1.0);
        conditioning.trance_depth = (conditioning.trance_depth + 0.035).clamp(0.0, 1.0);

        denied_writer.write(OverrideDeniedEvent {
            attempt_count: resistance.override_attempts,
            banner_text: banner,
        });
        if let Some(writer) = sfx_writer.as_mut() {
            writer.write(ChamberSfxEvent::new(ChamberSfxKind::OverrideDeniedChirp));
        }

        info!(
            target: "comply::director",
            attempts = resistance.override_attempts,
            resistance_remaining = conditioning.diegetic_resistance,
            banner,
            "Active Resistance trigger: OVERRIDE DENIED"
        );
    }

    // 3. Read unified elastic wrist-restraint tension (falling back to legacy calculation if absent).
    let (left_tension, right_tension) = if let Some(el) = elastic.as_deref()
        && el.active
    {
        (el.left.normalized_tension, el.right.normalized_tension)
    } else if let Some(snap) = snapshot.as_deref() {
        let left_anchor = resistance
            .left_wrist_anchor
            .unwrap_or(DEFAULT_LEFT_WRIST_ANCHOR);
        let right_anchor = resistance
            .right_wrist_anchor
            .unwrap_or(DEFAULT_RIGHT_WRIST_ANCHOR);
        let lt = if snap.left.tracked {
            compute_restraint_pull_tension(
                snap.left.local_pose.translation,
                left_anchor,
                HandSide::Left,
            )
        } else {
            0.0
        };
        let rt = if snap.right.tracked {
            compute_restraint_pull_tension(
                snap.right.local_pose.translation,
                right_anchor,
                HandSide::Right,
            )
        } else {
            0.0
        };
        (lt, rt)
    } else {
        (0.0, 0.0)
    };

    resistance.left_pull_tension = left_tension;
    resistance.right_pull_tension = right_tension;

    for (hand, tension, pan) in [
        (HandSide::Left, left_tension, -0.60_f32),
        (HandSide::Right, right_tension, 0.60_f32),
    ] {
        if tension > 0.05 {
            let mut just_strained = false;
            if tension >= 0.30 && resistance.strain_sfx_cooldown_secs <= 0.0 {
                resistance.strain_sfx_cooldown_secs = STRAIN_SFX_COOLDOWN_SECS;
                just_strained = true;
                // Gentle surge & resistance drain as the listener tests the cuffs.
                resistance.surge_intensity = resistance.surge_intensity.max(tension * 0.45);
                if let Some(writer) = sfx_writer.as_mut() {
                    writer.write(ChamberSfxEvent::new(ChamberSfxKind::RestraintStrain {
                        pan,
                        tension,
                    }));
                }
            }

            conditioning.diegetic_resistance =
                (conditioning.diegetic_resistance - 0.05 * tension * dt).clamp(0.0, 1.0);

            tension_writer.write(RestraintPullTensionEvent {
                hand,
                tension,
                just_strained,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComplyDirectorPlugin;
    use bevy::app::App;
    use bevy::ecs::message::Messages;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::NextState;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_media::{MediaPlaybackEndedEvent, MediaTransportCommand};
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use std::time::Duration;

    fn resistance_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_message::<MediaPlaybackEndedEvent>()
            .add_message::<MediaTransportCommand>()
            .add_message::<ChamberSfxEvent>()
            .init_resource::<XrInputSnapshot>()
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ));
        app
    }

    #[test]
    fn active_resistance_denies_override_drains_bar_and_never_interrupts_media() {
        let mut app = resistance_test_app();
        app.update();
        app.update();

        // Enter ConditioningActive in ActiveResistance mode.
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::ActiveResistance;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update(); // clear initial Play command from OnEnter(ConditioningActive)

        let res_before = app
            .world()
            .resource::<ConditioningState>()
            .diegetic_resistance;

        // Press armrest RELEASE / ABORT button -> fires OverrideDenied + chirp + drains Resistance!
        app.world_mut().write_message(ArmrestReleasePressedEvent);
        app.update();

        let resist = *app.world().resource::<ActiveResistanceState>();
        assert!(resist.active);
        assert_eq!(resist.override_attempts, 1);
        assert_eq!(
            resist.banner_text,
            "OVERRIDE DENIED — INCREASING CONDITIONING GAIN"
        );
        assert!(resist.banner_timer_secs > 2.5);
        assert!(resist.surge_intensity > 0.85);

        let res_after = app
            .world()
            .resource::<ConditioningState>()
            .diegetic_resistance;
        assert!(
            res_after <= res_before - 0.13,
            "Override Denied must drain diegetic_resistance (before={res_before}, after={res_after})"
        );

        let denied_msgs: Vec<_> = app
            .world()
            .resource::<Messages<OverrideDeniedEvent>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert_eq!(denied_msgs.len(), 1);

        let sfx_msgs: Vec<_> = app
            .world()
            .resource::<Messages<ChamberSfxEvent>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert!(
            sfx_msgs
                .iter()
                .any(|e| matches!(e.kind, ChamberSfxKind::OverrideDeniedChirp))
        );

        // Hard invariant: Active Resistance NEVER emits Pause/Stop on MediaTransportCommand!
        let transport_msgs: Vec<_> = app
            .world()
            .resource::<Messages<MediaTransportCommand>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert!(
            transport_msgs.is_empty(),
            "Active Resistance must NEVER pause or interrupt media playback, got {transport_msgs:?}"
        );
    }

    #[test]
    fn outward_wrist_pull_emits_tension_and_strain_sfx_only_in_active_resistance_mode() {
        let mut app = resistance_test_app();
        app.update();
        app.update();

        // Set resting hand poses before entering ConditioningActive so anchors capture cleanly.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.tracked = true;
            snap.left.local_pose.translation = Vec3::new(-0.30, 0.85, -0.35);
            snap.right.tracked = true;
            snap.right.local_pose.translation = Vec3::new(0.30, 0.85, -0.35);
        }

        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::ActiveResistance;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        // Pull left hand outward 0.30m past locked wrist anchor -> triggers tension & RestraintStrain SFX!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .left
            .local_pose
            .translation = Vec3::new(-0.60, 0.85, -0.35);
        app.update();

        let resist = *app.world().resource::<ActiveResistanceState>();
        assert!(
            resist.left_pull_tension > 0.5,
            "expected high left pull tension, got {}",
            resist.left_pull_tension
        );
        assert_eq!(resist.right_pull_tension, 0.0);

        let tensions: Vec<_> = app
            .world()
            .resource::<Messages<RestraintPullTensionEvent>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert_eq!(tensions.len(), 1);
        assert_eq!(tensions[0].hand, HandSide::Left);
        assert!(tensions[0].just_strained);

        let sfx: Vec<_> = app
            .world()
            .resource::<Messages<ChamberSfxEvent>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert!(
            sfx.iter()
                .any(|e| matches!(e.kind, ChamberSfxKind::RestraintStrain { .. }))
        );

        // Switch to PassiveSurrender -> resistance loop disables cleanly & ignores presses/pulls!
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .conditioning_mode = ConditioningMode::PassiveSurrender;
        app.world_mut().write_message(ArmrestReleasePressedEvent);
        app.update();

        let passive_resist = *app.world().resource::<ActiveResistanceState>();
        assert!(!passive_resist.active);
        assert_eq!(passive_resist.override_attempts, 0);
        assert_eq!(passive_resist.left_pull_tension, 0.0);
        assert_eq!(
            app.world()
                .resource::<Messages<OverrideDeniedEvent>>()
                .iter_current_update_messages()
                .count(),
            0
        );
    }
}
