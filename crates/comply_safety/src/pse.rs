use crate::profile::{PhotosensitivityTier, SafetyConfig};

/// Spatial resolution (width and height) of the temporal luminance history grid.
pub const PSE_HISTORY_GRID_SIZE: u32 = 16;

/// Procedural hypnotic visualizer parameters subject to mandatory CPU-side safety clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HypnoShaderParams {
    /// Oscillation / pulse frequency in Hz (strictly bounded below 3 Hz PSE danger band).
    pub pulse_hz: f32,
    /// Contrast modulation amplitude (`0.0..=1.0`).
    pub contrast_amp: f32,
    /// Spiral angular velocity in radians/second (signed; magnitude clamped by tier).
    pub spiral_rad_s: f32,
}

impl Default for HypnoShaderParams {
    fn default() -> Self {
        Self {
            pulse_hz: 0.4,
            contrast_amp: 0.25,
            spiral_rad_s: 0.25,
        }
    }
}

/// Temporal luminance damping limits enforced by `assets/shaders/pse_limiter.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PseLimiterProfile {
    /// Maximum allowed relative luminance change per second (`0.0..=1.0` units/sec).
    pub max_luminance_delta_per_sec: f32,
    /// Exponential moving average smoothing time constant (seconds) for the 16x16 history grid.
    pub history_blend_tau_secs: f32,
    /// Maximum regional contrast modulation swing (`0.0..=1.0`).
    pub max_contrast_swing: f32,
}

impl PhotosensitivityTier {
    /// Returns the temporal luminance damping profile for this safety tier.
    pub const fn pse_limiter_profile(self) -> PseLimiterProfile {
        match self {
            Self::StrictSafe => PseLimiterProfile {
                max_luminance_delta_per_sec: 0.28,
                history_blend_tau_secs: 0.45,
                max_contrast_swing: 0.35,
            },
            Self::GentleEntrainment => PseLimiterProfile {
                max_luminance_delta_per_sec: 0.65,
                history_blend_tau_secs: 0.22,
                max_contrast_swing: 0.55,
            },
            Self::ExpandedHypno => PseLimiterProfile {
                max_luminance_delta_per_sec: 1.35,
                history_blend_tau_secs: 0.11,
                max_contrast_swing: 0.75,
            },
        }
    }
}

impl SafetyConfig {
    /// Clamps procedural visualizer parameters (`pulse_hz`, `contrast_amp`, `spiral_rad_s`)
    /// to the hard bounds of the active [`PhotosensitivityTier`] before GPU uniform upload.
    pub fn clamp_shader_params(&self, params: HypnoShaderParams) -> HypnoShaderParams {
        let tier = self.photosensitivity_tier;
        let max_pulse = tier.max_pulse_hz();
        let max_contrast = tier.max_contrast_amp();
        let max_spiral = tier.max_spiral_rad_s();

        HypnoShaderParams {
            pulse_hz: finite_or_zero(params.pulse_hz).clamp(0.0, max_pulse),
            contrast_amp: finite_or_zero(params.contrast_amp).clamp(0.0, max_contrast),
            spiral_rad_s: finite_or_zero(params.spiral_rad_s).clamp(-max_spiral, max_spiral),
        }
    }

    /// Returns the active GPU post-process temporal luminance damping profile.
    pub fn pse_limiter_profile(&self) -> PseLimiterProfile {
        self.photosensitivity_tier.pse_limiter_profile()
    }
}

#[inline]
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_extreme_and_non_finite_shader_params_per_tier() {
        let extreme = HypnoShaderParams {
            pulse_hz: 15.0,
            contrast_amp: 1.0,
            spiral_rad_s: -12.0,
        };

        let mut cfg = SafetyConfig {
            photosensitivity_tier: PhotosensitivityTier::StrictSafe,
            ..Default::default()
        };
        let strict = cfg.clamp_shader_params(extreme);
        assert_eq!(strict.pulse_hz, 1.0);
        assert_eq!(strict.contrast_amp, 0.35);
        assert_eq!(strict.spiral_rad_s, -0.40);

        cfg.photosensitivity_tier = PhotosensitivityTier::GentleEntrainment;
        let gentle = cfg.clamp_shader_params(extreme);
        assert_eq!(gentle.pulse_hz, 2.5);
        assert_eq!(gentle.contrast_amp, 0.55);
        assert_eq!(gentle.spiral_rad_s, -0.85);

        cfg.photosensitivity_tier = PhotosensitivityTier::ExpandedHypno;
        let expanded = cfg.clamp_shader_params(extreme);
        assert!(
            expanded.pulse_hz < 3.0,
            "must stay below 3 Hz PSE danger band"
        );
        assert_eq!(expanded.contrast_amp, 0.75);
        assert_eq!(expanded.spiral_rad_s, -1.40);

        let nan_clamped = cfg.clamp_shader_params(HypnoShaderParams {
            pulse_hz: f32::NAN,
            contrast_amp: f32::INFINITY,
            spiral_rad_s: f32::NEG_INFINITY,
        });
        assert_eq!(nan_clamped.pulse_hz, 0.0);
        assert_eq!(nan_clamped.contrast_amp, 0.0);
        assert_eq!(nan_clamped.spiral_rad_s, 0.0);
    }

    #[test]
    fn pse_limiter_profiles_relax_monotonically_across_tiers() {
        let s = PhotosensitivityTier::StrictSafe.pse_limiter_profile();
        let g = PhotosensitivityTier::GentleEntrainment.pse_limiter_profile();
        let e = PhotosensitivityTier::ExpandedHypno.pse_limiter_profile();

        assert!(s.max_luminance_delta_per_sec < g.max_luminance_delta_per_sec);
        assert!(g.max_luminance_delta_per_sec < e.max_luminance_delta_per_sec);
        assert!(s.history_blend_tau_secs > g.history_blend_tau_secs);
        assert!(g.history_blend_tau_secs > e.history_blend_tau_secs);
    }
}
