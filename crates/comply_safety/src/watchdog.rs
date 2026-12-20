use bevy::app::{App, Plugin, PreUpdate};
use bevy::ecs::message::{Message, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Res, ResMut};
use bevy::time::Time;
use tracing::warn;

use crate::profile::SafetyConfig;
use crate::{ComplySet, EmergencyEjectEvent};

/// Default audio ramp-to-zero fade duration (ms) on emergency eject to avoid startling pops.
pub const EMERGENCY_AUDIO_FADE_MS: u32 = 150;

/// Maximum window (seconds) between two quick `Esc` presses to trigger emergency eject.
pub const DOUBLE_TAP_WINDOW_SECS: f32 = 0.50;

/// Immediate safety command instructing media/audio subsystems to smoothly ramp gain to `0.0`.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSafetyFadeCommand {
    pub fade_duration_ms: u32,
}

impl Default for AudioSafetyFadeCommand {
    fn default() -> Self {
        Self {
            fade_duration_ms: EMERGENCY_AUDIO_FADE_MS,
        }
    }
}

/// Reason why the hardware safeword watchdog triggered an emergency eject.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum SafewordTriggerReason {
    ChordHold,
    DoubleTapEscape,
    /// Immediate 1-frame trigger from browser-safe `[Shift+Backspace]` chord or on-screen Safeword button (`FEAT-47`).
    InstantWebChordOrButton,
}

/// Hardware-agnostic raw safety input bridge written by `comply_xr` in `PreUpdate`
/// strictly before [`ComplySet::SafetyWatchdog`].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SafewordInputState {
    /// True while the hardware safeword chord (both controllers Menu+Trigger, or Shift+Esc) is held.
    pub chord_held: bool,
    /// Single-frame pulse when the quick-tap safeword key (`Esc` or `Backspace`) is pressed.
    pub quick_tap_pressed: bool,
    /// Single-frame instant eject trigger (`Shift+Backspace` or out-of-fiction on-screen Safeword button).
    pub instant_eject_pressed: bool,
    /// Single-frame pulse when the meta-pause input (`Space`) is pressed.
    pub pause_toggled: bool,
}

/// Runtime timer and diagnostic state for [`SafetyWatchdogPlugin`].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct SafetyWatchdogState {
    /// Accumulated duration (seconds) the safeword chord has been continuously held.
    pub chord_held_secs: f32,
    /// Prevents repeated eject emissions while the user keeps holding the chord past threshold.
    pub chord_latched: bool,
    /// Elapsed time (seconds) since the first `Esc` quick-tap within the double-tap window.
    pub time_since_last_tap: Option<f32>,
    /// Total emergency ejects triggered during this process lifetime.
    pub triggered_count: u64,
    /// Most recent trigger mechanism.
    pub last_trigger_reason: Option<SafewordTriggerReason>,
}

/// Minimum enforced hardware safeword hold threshold (milliseconds).
pub const MIN_SAFEWORD_HOLD_MS: u32 = 150;

impl SafetyWatchdogState {
    /// Normalized hold progress (`0.0..=1.0`) toward `safeword_hold_ms`.
    pub fn chord_progress(&self, safeword_hold_ms: u32) -> f32 {
        let threshold_secs = (safeword_hold_ms.max(MIN_SAFEWORD_HOLD_MS) as f32) / 1000.0;
        (self.chord_held_secs / threshold_secs).clamp(0.0, 1.0)
    }
}

/// Unbypassable safety watchdog running first in `PreUpdate` ([`ComplySet::SafetyWatchdog`]).
#[derive(Default)]
pub struct SafetyWatchdogPlugin;

impl Plugin for SafetyWatchdogPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<AudioSafetyFadeCommand>()
            .init_resource::<SafewordInputState>()
            .init_resource::<SafetyWatchdogState>()
            .add_systems(
                PreUpdate,
                monitor_safeword_inputs.in_set(ComplySet::SafetyWatchdog),
            );
    }
}

fn monitor_safeword_inputs(
    real_time: Option<Res<bevy::time::Time<bevy::time::Real>>>,
    virtual_time: Option<Res<Time>>,
    mut input: ResMut<SafewordInputState>,
    mut safety: ResMut<SafetyConfig>,
    mut state: ResMut<SafetyWatchdogState>,
    mut eject_writer: MessageWriter<EmergencyEjectEvent>,
    mut audio_fade_writer: MessageWriter<AudioSafetyFadeCommand>,
) {
    // Prefer wall-clock `Time<Real>` so pausing/scaling `Time<Virtual>` can NEVER disable the
    // hardware safeword, falling back to `Time` when only manual virtual test time advances.
    let real_dt = real_time
        .as_deref()
        .map(|t| t.delta_secs())
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(0.0);
    let virt_dt = virtual_time
        .as_deref()
        .map(|t| t.delta_secs())
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(0.0);
    let dt = if real_dt > 0.0 { real_dt } else { virt_dt };
    let mut trigger_reason: Option<SafewordTriggerReason> = None;

    // 0. 1-frame immediate browser/UI Safeword trigger (`Shift+Backspace` or on-screen button).
    if input.instant_eject_pressed {
        input.instant_eject_pressed = false;
        trigger_reason = Some(SafewordTriggerReason::InstantWebChordOrButton);
    }

    // 1. Hardware safeword chord hold (default 600ms, minimum 150ms).
    if input.chord_held {
        state.chord_held_secs += dt;
        let threshold_secs = (safety.safeword_hold_ms.max(MIN_SAFEWORD_HOLD_MS) as f32) / 1000.0;
        if !state.chord_latched && state.chord_held_secs >= threshold_secs {
            state.chord_latched = true;
            trigger_reason = Some(SafewordTriggerReason::ChordHold);
        }
    } else {
        state.chord_held_secs = 0.0;
        state.chord_latched = false;
    }

    // 2. Desktop double-tap Escape within 0.50s window.
    if let Some(elapsed) = state.time_since_last_tap.as_mut() {
        *elapsed += dt;
        if *elapsed > DOUBLE_TAP_WINDOW_SECS {
            state.time_since_last_tap = None;
        }
    }

    if input.quick_tap_pressed {
        if state
            .time_since_last_tap
            .is_some_and(|elapsed| elapsed <= DOUBLE_TAP_WINDOW_SECS)
        {
            state.time_since_last_tap = None;
            if trigger_reason.is_none() {
                trigger_reason = Some(SafewordTriggerReason::DoubleTapEscape);
            }
        } else {
            state.time_since_last_tap = Some(0.0);
        }
    }

    // 3. Emit immediate emergency eject + 150ms audio ramp-to-zero command.
    if let Some(reason) = trigger_reason {
        safety.emergency_triggered = true;
        state.triggered_count += 1;
        state.last_trigger_reason = Some(reason);
        eject_writer.write(EmergencyEjectEvent);
        audio_fade_writer.write(AudioSafetyFadeCommand {
            fade_duration_ms: EMERGENCY_AUDIO_FADE_MS,
        });
        warn!(
            target: "comply::safety",
            ?reason,
            fade_ms = EMERGENCY_AUDIO_FADE_MS,
            "SAFEWORD TRIGGERED — issuing EmergencyEjectEvent and 150ms audio fade-to-zero"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::message::Messages;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use std::time::Duration;

    fn watchdog_test_app(step_ms: u64) -> App {
        let mut app = App::new();
        app.insert_resource(crate::ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                step_ms,
            )))
            .add_plugins((TimePlugin, crate::ComplySafetyPlugin));
        app
    }

    #[test]
    fn chord_hold_triggers_after_configured_hold_ms_and_latches() {
        let mut app = watchdog_test_app(100);
        app.update();

        // Hold chord for 500ms (< 600ms default) -> must not trigger yet.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .chord_held = true;
        for _ in 0..5 {
            app.update();
        }
        assert!(!app.world().resource::<SafetyConfig>().emergency_triggered);
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .triggered_count,
            0
        );

        // Next 100ms reaches 600ms -> triggers once and emits 150ms audio fade.
        app.update();
        assert!(app.world().resource::<SafetyConfig>().emergency_triggered);
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .triggered_count,
            1
        );
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .last_trigger_reason,
            Some(SafewordTriggerReason::ChordHold)
        );
        let fades: Vec<_> = app
            .world()
            .resource::<Messages<AudioSafetyFadeCommand>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert_eq!(
            fades,
            vec![AudioSafetyFadeCommand {
                fade_duration_ms: 150
            }]
        );

        // Keeping chord held must not re-fire while latched.
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .triggered_count,
            1
        );

        // Releasing resets latch.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .chord_held = false;
        app.update();
        assert!(!app.world().resource::<SafetyWatchdogState>().chord_latched);
    }

    #[test]
    fn double_tap_escape_triggers_within_window_and_ignores_slow_taps() {
        let mut app = watchdog_test_app(200);
        app.update();

        // First tap.
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = false;
        assert!(!app.world().resource::<SafetyConfig>().emergency_triggered);

        // Wait 600ms (> 500ms window) -> window expires.
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .time_since_last_tap,
            None
        );

        // New first tap, then second tap 200ms later -> triggers immediately!
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = false;

        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();

        assert!(app.world().resource::<SafetyConfig>().emergency_triggered);
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .last_trigger_reason,
            Some(SafewordTriggerReason::DoubleTapEscape)
        );
    }

    #[test]
    fn instant_web_chord_or_button_triggers_in_one_frame() {
        let mut app = watchdog_test_app(16);
        app.update();

        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .instant_eject_pressed = true;
        app.update();

        assert!(app.world().resource::<SafetyConfig>().emergency_triggered);
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .last_trigger_reason,
            Some(SafewordTriggerReason::InstantWebChordOrButton)
        );
        assert!(
            !app.world()
                .resource::<SafewordInputState>()
                .instant_eject_pressed
        );
    }
}
