use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use bevy::math::Vec2;
use bevy::state::state::State;
use bevy::time::Time;
use comply_safety::ComfortConfig;
use comply_xr::XrTelemetry;

use crate::focus_lock::ForcedFocusLockState;
use crate::pacing::{GAZE_DEADZONE_DEG, GAZE_LOOK_AWAY_DEG};
use crate::state::SessionState;

/// Active gaze capture comfort zone based on HMD deviation from the primary focal anchor.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum GazeZone {
    /// `< 12°`: Pure clarity; 100% sharpness, zero vignette, full ambient balance.
    #[default]
    Deadzone,
    /// `12°..32°`: Subtle peripheral shutter vignette & directional center-guide chevrons.
    Drift,
    /// `>= 32°`: Comfort-capped vignette and gentle ambient attenuation.
    LookAway,
}

impl GazeZone {
    pub fn from_deviation_deg(deg: f32) -> Self {
        let d = deg.abs();
        if d < GAZE_DEADZONE_DEG {
            Self::Deadzone
        } else if d < GAZE_LOOK_AWAY_DEG {
            Self::Drift
        } else {
            Self::LookAway
        }
    }
}

/// Live state for the Comfort-Safe Gaze Capture vignette, directional chevrons, and ambient
/// attenuation.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct GazeCaptureState {
    pub zone: GazeZone,
    /// Current peripheral shutter vignette strength (`0.0..=ComfortConfig.max_vignette_strength`).
    pub vignette_strength: f32,
    /// Intensity of soft directional center-guide chevrons (`0.0..=1.0`).
    pub chevron_intensity: f32,
    /// Normalized 2D screen-space vector pointing from current gaze back toward the focal center
    /// (`+X` = anchor is to the right, `+Y` = anchor is above).
    pub guide_direction: Vec2,
    /// Ambient chamber audio multiplier (`1.0` at center -> `0.45` when looking away; never ducks voice).
    pub ambient_attenuation: f32,
    /// Consecutive seconds spent in `GazeZone::LookAway`.
    pub look_away_secs: f32,
}

impl Default for GazeCaptureState {
    fn default() -> Self {
        Self {
            zone: GazeZone::Deadzone,
            vignette_strength: 0.0,
            chevron_intensity: 0.0,
            guide_direction: Vec2::ZERO,
            ambient_attenuation: 1.0,
            look_away_secs: 0.0,
        }
    }
}

impl GazeCaptureState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Steps the gaze-capture zones, vignette, guide chevrons, and ambient attenuation by one frame
    /// `dt_secs` (seconds).
    pub fn step(
        &mut self,
        dt_secs: f32,
        active_conditioning: bool,
        xr: &XrTelemetry,
        comfort: &ComfortConfig,
    ) {
        let dt = dt_secs.clamp(0.0, 0.25);
        if dt <= 0.0 {
            return;
        }

        // Outside active conditioning (or if no focal anchor exists), restore 100% clarity immediately.
        if !active_conditioning || !xr.has_focal_anchor {
            self.zone = GazeZone::Deadzone;
            self.vignette_strength = 0.0;
            self.chevron_intensity = 0.0;
            self.guide_direction = Vec2::ZERO;
            self.ambient_attenuation = 1.0;
            self.look_away_secs = 0.0;
            return;
        }

        let dev = xr.gaze_deviation_deg.abs();
        self.zone = GazeZone::from_deviation_deg(dev);

        // Compute normalized 2D guide vector pointing back toward the primary focal anchor.
        let raw_dir = Vec2::new(xr.gaze_yaw_offset_deg, xr.gaze_pitch_offset_deg);
        self.guide_direction = if raw_dir.length_squared() > 1e-4 {
            raw_dir.normalize()
        } else {
            Vec2::ZERO
        };

        let max_vig = if comfort.enable_vignette_narrowing {
            comfort.max_vignette_strength.clamp(0.0, 0.85)
        } else {
            0.0
        };

        let (target_vig, target_chevron, target_ambience) = match self.zone {
            GazeZone::Deadzone => {
                self.look_away_secs = 0.0;
                (0.0, 0.0, 1.0)
            }
            GazeZone::Drift => {
                self.look_away_secs = (self.look_away_secs - dt * 2.0).max(0.0);
                let frac = ((dev - GAZE_DEADZONE_DEG) / (GAZE_LOOK_AWAY_DEG - GAZE_DEADZONE_DEG))
                    .clamp(0.0, 1.0);
                (
                    max_vig * (0.18 + 0.57 * frac),
                    0.25 + 0.55 * frac,
                    1.0 - 0.35 * frac,
                )
            }
            GazeZone::LookAway => {
                self.look_away_secs += dt;
                (max_vig, 1.0, 0.45)
            }
        };

        // Fast clarity restoration when returning to center (~65ms), smooth comfortable narrowing (~260ms).
        let vig_tau = if target_vig < self.vignette_strength {
            0.065
        } else {
            0.26
        };
        let vig_alpha = (1.0 - (-dt / vig_tau).exp()).clamp(0.0, 1.0);
        self.vignette_strength = (self.vignette_strength
            + (target_vig - self.vignette_strength) * vig_alpha)
            .clamp(0.0, max_vig);
        if target_vig == 0.0 && self.vignette_strength < 0.005 {
            self.vignette_strength = 0.0;
        }

        let chev_alpha = (1.0 - (-dt / 0.12).exp()).clamp(0.0, 1.0);
        self.chevron_intensity = (self.chevron_intensity
            + (target_chevron - self.chevron_intensity) * chev_alpha)
            .clamp(0.0, 1.0);
        if target_chevron == 0.0 && self.chevron_intensity < 0.005 {
            self.chevron_intensity = 0.0;
        }

        let amb_alpha = (1.0 - (-dt / 0.22).exp()).clamp(0.0, 1.0);
        self.ambient_attenuation = (self.ambient_attenuation
            + (target_ambience - self.ambient_attenuation) * amb_alpha)
            .clamp(0.35, 1.0);
    }
}

/// Resets [`GazeCaptureState`] cleanly on session transitions.
pub fn reset_gaze_capture_state(mut gaze: ResMut<GazeCaptureState>) {
    gaze.reset();
}

/// Immediately zeroes vignette and chevrons on frame 1 of `EmergencyEjectEvent`.
pub fn handle_emergency_eject_gaze_capture(
    mut eject_events: bevy::ecs::message::MessageReader<comply_safety::EmergencyEjectEvent>,
    mut gaze: ResMut<GazeCaptureState>,
) {
    if eject_events.read().next().is_some() {
        gaze.reset();
    }
}

/// Updates [`GazeCaptureState`] every frame in `ComplySet::DirectorLogic`.
#[allow(clippy::too_many_arguments)]
pub fn update_gaze_capture(
    time: Option<Res<Time>>,
    state: Res<State<SessionState>>,
    safety: Option<Res<comply_safety::SafetyConfig>>,
    comfort: Res<ComfortConfig>,
    xr: Option<Res<XrTelemetry>>,
    focus_lock: Option<Res<ForcedFocusLockState>>,
    mut gaze: ResMut<GazeCaptureState>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 60.0)
        .clamp(0.0, 0.25);

    let emergency = safety.as_deref().is_some_and(|s| s.emergency_triggered);
    let active = *state.get() == SessionState::ConditioningActive && !emergency;
    let xr_val = xr.as_deref().copied().unwrap_or_default();

    gaze.step(dt, active, &xr_val, &comfort);

    // Compound comfort-bounded shutter narrowing & ambient attenuation when opt-in Forced Focus Lock
    // detects off-target drift (`FEAT-32`).
    if active
        && let Some(fl) = focus_lock.as_deref()
        && fl.active
        && fl.correction_intensity > 0.005
    {
        let corr = fl.correction_intensity.clamp(0.0, 1.0);
        if comfort.enable_vignette_narrowing {
            let max_vig = comfort.max_vignette_strength.clamp(0.0, 0.85);
            let focus_vig = max_vig * corr;
            gaze.vignette_strength = gaze.vignette_strength.max(focus_vig).clamp(0.0, max_vig);
        }
        let focus_amb = (1.0 - 0.55 * corr).clamp(0.35, 1.0);
        gaze.ambient_attenuation = gaze.ambient_attenuation.min(focus_amb);
        gaze.chevron_intensity = gaze.chevron_intensity.max(corr);
        if fl.guide_dir_2d.length_squared() > 1e-4 {
            gaze.guide_direction = fl.guide_dir_2d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadzone_drift_and_lookaway_enforce_vignette_cap_and_clarity_restoration() {
        let mut gaze = GazeCaptureState::default();
        let comfort = ComfortConfig {
            enable_vignette_narrowing: true,
            max_vignette_strength: 0.55,
            ..Default::default()
        };

        // 1. Deadzone (< 12°): 100% clarity, zero vignette, full ambience.
        let centered_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 5.0,
            gaze_yaw_offset_deg: 5.0,
            gaze_pitch_offset_deg: 0.0,
            ..Default::default()
        };
        for _ in 0..10 {
            gaze.step(0.1, true, &centered_xr, &comfort);
        }
        assert_eq!(gaze.zone, GazeZone::Deadzone);
        assert_eq!(gaze.vignette_strength, 0.0);
        assert_eq!(gaze.ambient_attenuation, 1.0);

        // 2. Drift zone (22°): partial comfort-bounded vignette & guide chevrons.
        let drift_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 22.0,
            gaze_yaw_offset_deg: -22.0,
            gaze_pitch_offset_deg: 0.0,
            ..Default::default()
        };
        for _ in 0..10 {
            gaze.step(0.1, true, &drift_xr, &comfort);
        }
        assert_eq!(gaze.zone, GazeZone::Drift);
        assert!(
            gaze.vignette_strength > 0.15
                && gaze.vignette_strength <= comfort.max_vignette_strength
        );
        assert!(gaze.chevron_intensity > 0.4);
        assert!(
            gaze.guide_direction.x < -0.95,
            "guide must point left back to anchor"
        );

        // 3. Look-Away (> 35°): vignette strictly capped & ambience attenuated.
        let away_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 45.0,
            gaze_yaw_offset_deg: -45.0,
            gaze_pitch_offset_deg: 0.0,
            ..Default::default()
        };
        for _ in 0..25 {
            gaze.step(0.1, true, &away_xr, &comfort);
            assert!(
                gaze.vignette_strength <= comfort.max_vignette_strength + 1e-5,
                "vignette must NEVER exceed ComfortConfig.max_vignette_strength"
            );
        }
        assert_eq!(gaze.zone, GazeZone::LookAway);
        assert!(gaze.ambient_attenuation < 0.55);

        // 4. Return gaze to center -> restores 100% clarity rapidly!
        for _ in 0..6 {
            gaze.step(0.1, true, &centered_xr, &comfort);
        }
        assert_eq!(gaze.zone, GazeZone::Deadzone);
        assert_eq!(gaze.vignette_strength, 0.0);
        assert!(gaze.ambient_attenuation > 0.92);
    }

    #[test]
    fn disabling_vignette_in_comfort_config_is_honored() {
        let mut gaze = GazeCaptureState::default();
        let comfort = ComfortConfig {
            enable_vignette_narrowing: false,
            max_vignette_strength: 0.55,
            ..Default::default()
        };
        let away_xr = XrTelemetry {
            has_focal_anchor: true,
            gaze_deviation_deg: 50.0,
            gaze_yaw_offset_deg: -50.0,
            ..Default::default()
        };
        for _ in 0..40 {
            gaze.step(0.1, true, &away_xr, &comfort);
        }
        assert_eq!(gaze.vignette_strength, 0.0);
    }
}
