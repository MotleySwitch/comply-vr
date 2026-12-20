use std::f32::consts::TAU;

use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::ResMut;

use crate::EmergencyEjectEvent;

/// Deliberate hold duration (seconds) required in `IntakeLobby` to unlock the session-only PSE waiver.
pub const PHOTIC_HOLD_UNLOCK_SECS: f32 = 1.5;

/// Mandatory soft fade-in duration (seconds) when entering `ConditioningActive` so pulses never start abruptly.
pub const PHOTIC_RAMP_IN_SECS: f32 = 8.0;

/// Minimum allowed custom photic frequency (Hz).
pub const PHOTIC_MIN_HZ: f32 = 1.0;

/// Hard maximum allowed custom photic frequency (Hz).
pub const PHOTIC_MAX_HZ: f32 = 20.0;

/// Frequency threshold (Hz) above which the UI displays a high-sensitivity caution indicator.
pub const PHOTIC_HIGH_RISK_CAUTION_HZ: f32 = 14.0;

/// Minimum allowed photic brightness ceiling (`10%`).
pub const PHOTIC_MIN_BRIGHTNESS: f32 = 0.10;

/// Hard maximum allowed photic brightness ceiling (`65%`).
pub const PHOTIC_MAX_BRIGHTNESS: f32 = 0.65;

/// Maximum allowed pure red-channel excess (`R - max(G, B)`) to prevent high-risk saturated crimson strobes.
pub const PHOTIC_MAX_RED_EXCESS: f32 = 0.32;

/// Plain-language PSE medical seizure disclosure shown in `IntakeLobby` prior to unlocking.
pub const PHOTIC_MEDICAL_WARNING: &str = "PSE MEDICAL WARNING: Flashing light entrainment above 3 Hz can trigger photosensitive epileptic seizures, migraines, or nausea even with no prior history. Do NOT unlock if you or a close relative have a history of epilepsy or light sensitivity. Unlocks for THIS SESSION ONLY; never saved to disk; BYOM videos stay PSE-damped.";

/// Optical rendering layout for the opt-in AVE Flashing Entrainment Headset.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum PhoticDisplayMode {
    /// Soft glowing perimeter diffuser halo keeping the central video/spiral 100% clear (default).
    #[default]
    PeripheralRing,
    /// Soft full-field translucent frosted-goggle wash for audio-only or closed-eye sessions.
    GanzfeldWash,
    /// Classic AVS bilateral stimulation pulsing Left and Right eyes 180° out of phase.
    DualHemisphereAlternating,
}

impl PhoticDisplayMode {
    pub const fn next(self) -> Self {
        match self {
            Self::PeripheralRing => Self::GanzfeldWash,
            Self::GanzfeldWash => Self::DualHemisphereAlternating,
            Self::DualHemisphereAlternating => Self::PeripheralRing,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PeripheralRing => "Peripheral Ring",
            Self::GanzfeldWash => "Ganzfeld Wash",
            Self::DualHemisphereAlternating => "Dual-Eye Alternating",
        }
    }

    pub const fn shader_index(self) -> f32 {
        match self {
            Self::PeripheralRing => 0.0,
            Self::GanzfeldWash => 1.0,
            Self::DualHemisphereAlternating => 2.0,
        }
    }
}

/// Selectable physical & optical style for the opt-in AVE Flashing Entrainment Headset (`FEAT-60`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum EntrainmentVisorStyle {
    /// Sleek clinical wide-frame entrainment visor (default, `FEAT-31` / `FEAT-59`).
    #[default]
    ClinicalVisor,
    /// Sculpted matte-rubber full-face gas mask respirator with twin circular eyepieces & canisters (`FEAT-60`).
    GasMaskRespirator,
}

impl EntrainmentVisorStyle {
    pub const ALL: [Self; 2] = [Self::ClinicalVisor, Self::GasMaskRespirator];

    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub const fn next(self) -> Self {
        match self {
            Self::ClinicalVisor => Self::GasMaskRespirator,
            Self::GasMaskRespirator => Self::ClinicalVisor,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::ClinicalVisor => Self::GasMaskRespirator,
            Self::GasMaskRespirator => Self::ClinicalVisor,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ClinicalVisor => "Clinical Visor",
            Self::GasMaskRespirator => "Gas Mask",
        }
    }

    pub const fn short_description(self) -> &'static str {
        match self {
            Self::ClinicalVisor => "Wide clinical entrainment visor with perimeter LED pods",
            Self::GasMaskRespirator => {
                "Full-face rubber respirator with twin circular eyepieces & filter canisters"
            }
        }
    }

    pub const fn shader_style_index(self) -> f32 {
        match self {
            Self::ClinicalVisor => 0.0,
            Self::GasMaskRespirator => 1.0,
        }
    }
}

/// Curated brainwave photic entrainment frequency programs.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum EntrainmentProgram {
    /// Smooth ramp `8.0 Hz -> 5.5 Hz` over 120s (classic deep hypnotic/meditative Theta).
    #[default]
    ThetaTrance,
    /// Smooth ramp `11.5 Hz -> 10.0 Hz` over 90s (calm, alert Alpha).
    AlphaCalm,
    /// Smooth ramp `2.5 Hz -> 1.5 Hz` over 120s (deep slow-wave Delta).
    DeltaDrift,
    /// User-selected manual frequency (`1.0..=20.0 Hz`).
    CustomHz,
}

impl EntrainmentProgram {
    pub const fn next(self) -> Self {
        match self {
            Self::ThetaTrance => Self::AlphaCalm,
            Self::AlphaCalm => Self::DeltaDrift,
            Self::DeltaDrift => Self::CustomHz,
            Self::CustomHz => Self::ThetaTrance,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ThetaTrance => "Theta (8 -> 5.5 Hz)",
            Self::AlphaCalm => "Alpha (11.5 -> 10 Hz)",
            Self::DeltaDrift => "Delta (2.5 -> 1.5 Hz)",
            Self::CustomHz => "Custom Hz",
        }
    }

    /// Evaluates the current target pulse frequency (Hz), strictly bounded to `1.0..=20.0 Hz`.
    pub fn target_hz(self, elapsed_secs: f32, custom_hz: f32) -> f32 {
        let t = elapsed_secs.max(0.0);
        let hz = match self {
            Self::ThetaTrance => {
                let k = (t / 120.0).clamp(0.0, 1.0);
                8.0 + (5.5 - 8.0) * k
            }
            Self::AlphaCalm => {
                let k = (t / 90.0).clamp(0.0, 1.0);
                11.5 + (10.0 - 11.5) * k
            }
            Self::DeltaDrift => {
                let k = (t / 120.0).clamp(0.0, 1.0);
                2.5 + (1.5 - 2.5) * k
            }
            Self::CustomHz => custom_hz,
        };
        if hz.is_finite() {
            hz.clamp(PHOTIC_MIN_HZ, PHOTIC_MAX_HZ)
        } else {
            5.5
        }
    }
}

/// Smooth optical waveform shaping (never harsh 0->1 square-wave strobing).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum PhoticWaveform {
    /// Pure smooth sinusoidal modulation (default).
    #[default]
    Sinusoidal,
    /// Rounded trapezoid with >= 25% smooth rise and fall edges (no instantaneous step).
    SoftTrapezoid,
}

impl PhoticWaveform {
    pub const fn next(self) -> Self {
        match self {
            Self::Sinusoidal => Self::SoftTrapezoid,
            Self::SoftTrapezoid => Self::Sinusoidal,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sinusoidal => "Sinusoidal",
            Self::SoftTrapezoid => "Soft Trapezoid",
        }
    }

    /// Evaluates normalized pulse brightness in `[0.0, 1.0]` at `phase_rad`.
    pub fn evaluate(self, phase_rad: f32) -> f32 {
        if !phase_rad.is_finite() {
            return 0.0;
        }
        match self {
            Self::Sinusoidal => 0.5 - 0.5 * phase_rad.cos(),
            Self::SoftTrapezoid => {
                // Phase in [0, 1): 0..0.25 smooth rise, 0.25..0.50 crest, 0.50..0.75 smooth fall, 0.75..1.0 trough.
                let u = (phase_rad / TAU).rem_euclid(1.0);
                if u < 0.25 {
                    let s = u / 0.25;
                    s * s * (3.0 - 2.0 * s)
                } else if u < 0.50 {
                    1.0
                } else if u < 0.75 {
                    let s = (u - 0.50) / 0.25;
                    1.0 - s * s * (3.0 - 2.0 * s)
                } else {
                    0.0
                }
            }
        }
    }
}

/// Enforces the **Saturated-Red Guard**: clamps pure red excess (`R - max(G, B)`) to
/// `<= PHOTIC_MAX_RED_EXCESS` (`0.32`) because high-saturation pure-red flashes are the strongest
/// known photosensitive epilepsy trigger.
pub fn apply_saturated_red_guard(rgb: [f32; 3]) -> [f32; 3] {
    let r = if rgb[0].is_finite() {
        rgb[0].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let g = if rgb[1].is_finite() {
        rgb[1].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let b = if rgb[2].is_finite() {
        rgb[2].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let max_gb = g.max(b);
    let safe_r = r.min(max_gb + PHOTIC_MAX_RED_EXCESS);
    [safe_r, g, b]
}

/// Strictly RAM-only configuration for the opt-in AVE Flashing Entrainment Headset (`FEAT-31`).
///
/// **Never serialized to `profile.toml`** and never unlockable via CLI or `.comply.toml` sidecars.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct EntrainmentHeadsetConfig {
    /// Active ONLY when both `enabled == true` AND `EntrainmentUnlockState.unlocked_for_session == true`.
    pub enabled: bool,
    pub program: EntrainmentProgram,
    pub display_mode: PhoticDisplayMode,
    pub waveform: PhoticWaveform,
    /// Relative brightness ceiling (`0.10..=0.65`, default `0.30`).
    pub brightness_cap: f32,
    /// Manual frequency in Hz when `program == EntrainmentProgram::CustomHz` (`1.0..=20.0`, default `6.0`).
    pub custom_hz: f32,
    /// When `true` and `BinauralBeatPreset` is active in `comply_dsp`, phase-locks optical Hz to audio beat Hz.
    pub lock_to_binaural_beat: bool,
    /// When `true` (default), blocks all subject vision outside the entrainment visor's optical
    /// viewport using both the opaque 3D face cowl and the FOV/IPD-invariant shader aperture mask.
    pub block_peripheral_vision: bool,
    /// Physical & optical headset frame style (`FEAT-60`, strictly RAM-only).
    pub visor_style: EntrainmentVisorStyle,
}

impl Default for EntrainmentHeadsetConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            program: EntrainmentProgram::ThetaTrance,
            display_mode: PhoticDisplayMode::PeripheralRing,
            waveform: PhoticWaveform::Sinusoidal,
            brightness_cap: 0.30,
            custom_hz: 6.0,
            lock_to_binaural_beat: true,
            block_peripheral_vision: true,
            visor_style: EntrainmentVisorStyle::ClinicalVisor,
        }
    }
}

impl EntrainmentHeadsetConfig {
    pub fn step_brightness(&mut self, delta: f32) {
        let base = self.clamped_brightness();
        let d = if delta.is_finite() { delta } else { 0.0 };
        self.brightness_cap = (base + d).clamp(PHOTIC_MIN_BRIGHTNESS, PHOTIC_MAX_BRIGHTNESS);
    }

    pub fn step_custom_hz(&mut self, delta: f32) {
        let base = if self.custom_hz.is_finite() {
            self.custom_hz
        } else {
            6.0
        };
        let d = if delta.is_finite() { delta } else { 0.0 };
        self.custom_hz = (base + d).clamp(PHOTIC_MIN_HZ, PHOTIC_MAX_HZ);
    }

    pub fn clamped_brightness(&self) -> f32 {
        if self.brightness_cap.is_finite() {
            self.brightness_cap
                .clamp(PHOTIC_MIN_BRIGHTNESS, PHOTIC_MAX_BRIGHTNESS)
        } else {
            0.30
        }
    }

    pub fn is_high_risk_band(&self, effective_hz: f32) -> bool {
        effective_hz >= PHOTIC_HIGH_RISK_CAUTION_HZ
    }
}

/// Strictly RAM-only session unlock & two-step medical waiver tracker (`FEAT-31`).
///
/// Resets to fully locked on every app boot and immediately re-locks on `EmergencyEjectEvent`.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct EntrainmentUnlockState {
    pub waiver_acknowledged: bool,
    pub hold_progress_secs: f32,
    pub unlocked_for_session: bool,
}

impl EntrainmentUnlockState {
    /// Advances the deliberate `1.5s` hold-to-unlock gate while held (resets cleanly if released early).
    /// Returns `true` on the frame the session unlock completes.
    pub fn tick_hold(&mut self, held: bool, dt_secs: f32) -> bool {
        if self.unlocked_for_session {
            return false;
        }
        if !self.waiver_acknowledged || !held {
            self.hold_progress_secs = 0.0;
            return false;
        }
        let dt = if dt_secs.is_finite() {
            dt_secs.clamp(0.0, 0.25)
        } else {
            0.0
        };
        self.hold_progress_secs = (self.hold_progress_secs + dt).min(PHOTIC_HOLD_UNLOCK_SECS);
        if self.hold_progress_secs >= PHOTIC_HOLD_UNLOCK_SECS {
            self.unlocked_for_session = true;
            true
        } else {
            false
        }
    }

    pub fn hold_fraction(&self) -> f32 {
        (self.hold_progress_secs / PHOTIC_HOLD_UNLOCK_SECS).clamp(0.0, 1.0)
    }

    /// Immediately revokes session unlock and resets waiver progress.
    pub fn lock_and_reset(&mut self) {
        self.waiver_acknowledged = false;
        self.hold_progress_secs = 0.0;
        self.unlocked_for_session = false;
    }
}

/// Immediately disarms the flashing entrainment headset and revokes the session waiver on the exact
/// same `PreUpdate` frame as `EmergencyEjectEvent` (`0ms` cutoff).
pub fn handle_emergency_eject_photic(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    mut cfg: ResMut<EntrainmentHeadsetConfig>,
    mut unlock: ResMut<EntrainmentUnlockState>,
) {
    if eject_events.read().next().is_some() {
        cfg.enabled = false;
        unlock.lock_and_reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::UserProfile;

    #[test]
    fn photic_bypass_is_ram_only_never_serialized_and_requires_two_step_hold() {
        // UserProfile serialized TOML must NEVER contain any photic unlock / PSE bypass fields.
        let serialized =
            toml::to_string_pretty(&UserProfile::default()).expect("serialize profile");
        assert!(!serialized.contains("photic"));
        assert!(!serialized.contains("unlocked_for_session"));
        assert!(!serialized.contains("entrainment_headset"));
        assert!(!serialized.contains("block_peripheral_vision"));
        assert!(!serialized.contains("visor_style"));

        // Fresh boot starts strictly locked and disabled, with peripheral seal defaulting to enabled.
        let cfg = EntrainmentHeadsetConfig::default();
        let mut unlock = EntrainmentUnlockState::default();
        assert!(!cfg.enabled);
        assert!(cfg.block_peripheral_vision);
        assert_eq!(cfg.visor_style, EntrainmentVisorStyle::ClinicalVisor);
        assert!(!unlock.unlocked_for_session);

        // Holding without acknowledging medical waiver cannot unlock.
        for _ in 0..20 {
            assert!(!unlock.tick_hold(true, 0.1));
        }
        assert!(!unlock.unlocked_for_session);

        // Acknowledging waiver + releasing early resets hold progress (dt clamped <= 0.25s/frame).
        unlock.waiver_acknowledged = true;
        for _ in 0..4 {
            unlock.tick_hold(true, 0.2);
        }
        assert!(unlock.hold_fraction() > 0.4);
        unlock.tick_hold(false, 0.1);
        assert_eq!(unlock.hold_progress_secs, 0.0);
        assert!(!unlock.unlocked_for_session);

        // Holding continuously for 1.5s unlocks for this session only.
        let mut unlocked_now = false;
        for _ in 0..16 {
            if unlock.tick_hold(true, 0.1) {
                unlocked_now = true;
            }
        }
        assert!(unlocked_now);
        assert!(unlock.unlocked_for_session);
    }

    #[test]
    fn saturated_red_guard_waveforms_and_programs_enforce_medical_bounds() {
        // Pure saturated crimson [1.0, 0.0, 0.0] must be clamped to red <= 0.32.
        let safe_red = apply_saturated_red_guard([1.0, 0.0, 0.0]);
        assert!((safe_red[0] - PHOTIC_MAX_RED_EXCESS).abs() < 1e-5);
        assert_eq!(safe_red[1], 0.0);
        assert_eq!(safe_red[2], 0.0);

        // Balanced warm amber [0.95, 0.68, 0.22] preserves natural warmth while bounding red excess.
        let warm = apply_saturated_red_guard([0.95, 0.68, 0.22]);
        assert!(warm[0] - warm[1].max(warm[2]) <= PHOTIC_MAX_RED_EXCESS + 1e-5);

        // Frequency programs stay strictly within 1.0..=20.0 Hz even with extreme custom inputs.
        assert!((EntrainmentProgram::ThetaTrance.target_hz(0.0, 6.0) - 8.0).abs() < 1e-4);
        assert!((EntrainmentProgram::ThetaTrance.target_hz(120.0, 6.0) - 5.5).abs() < 1e-4);
        assert_eq!(EntrainmentProgram::CustomHz.target_hz(0.0, 99.0), 20.0);
        assert_eq!(EntrainmentProgram::CustomHz.target_hz(0.0, -5.0), 1.0);

        // Both waveforms stay smoothly bounded in [0, 1] with smooth ramps.
        for wf in [PhoticWaveform::Sinusoidal, PhoticWaveform::SoftTrapezoid] {
            for step in 0..100 {
                let v = wf.evaluate((step as f32 / 100.0) * TAU);
                assert!((0.0..=1.0).contains(&v));
            }
        }
    }

    #[test]
    fn entrainment_visor_style_cycles_and_maps_shader_indices() {
        let all = EntrainmentVisorStyle::all();
        assert_eq!(all.len(), 2);
        assert_eq!(
            EntrainmentVisorStyle::default(),
            EntrainmentVisorStyle::ClinicalVisor
        );

        let clinical = EntrainmentVisorStyle::ClinicalVisor;
        let gas_mask = clinical.next();
        assert_eq!(gas_mask, EntrainmentVisorStyle::GasMaskRespirator);
        assert_eq!(gas_mask.next(), clinical);
        assert_eq!(clinical.prev(), gas_mask);
        assert_eq!(gas_mask.prev(), clinical);

        assert_eq!(clinical.label(), "Clinical Visor");
        assert_eq!(gas_mask.label(), "Gas Mask");
        assert!(!clinical.short_description().is_empty());
        assert!(!gas_mask.short_description().is_empty());
        assert_eq!(clinical.shader_style_index(), 0.0);
        assert_eq!(gas_mask.shader_style_index(), 1.0);
    }
}
