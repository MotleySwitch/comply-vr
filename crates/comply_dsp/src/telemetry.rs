use bevy::ecs::resource::Resource;

/// Number of stereo waveform points exposed to oscilloscope shaders (`crt_oscilloscope.wgsl`).
pub const WAVEFORM_POINTS: usize = 128;

/// Smoothed real-time audio spectrum, speech VAD, stereo balance, and waveform telemetry.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct AudioTelemetry {
    /// Total stereo RMS level (`0.0..=1.0`).
    pub rms_total: f32,
    /// Sub-bass band energy (`20–80 Hz`, `0.0..=1.0`).
    pub sub_bass: f32,
    /// Bass band energy (`80–150 Hz`, `0.0..=1.0`).
    pub bass: f32,
    /// Human speech band energy (`300–3400 Hz`, `0.0..=1.0`).
    pub vocal_energy: f32,
    /// High-frequency brilliance/shimmer energy (`4–16 kHz`, `0.0..=1.0`).
    pub highs: f32,
    /// Hysteresis-filtered speech Voice Activity Detection flag.
    pub voice_active: bool,
    /// Stereo pan balance (`-1.0` = hard left, `0.0` = centered, `+1.0` = hard right).
    pub stereo_pan: f32,
    /// Normalized L/R phase correlation (`-1.0` = inverted, `0.0` = uncorrelated, `+1.0` = mono/in-phase).
    pub stereo_correlation: f32,
    /// Rolling 30-second loudness envelope (`0.0..=1.0`) distinguishing quiet vs. climactic passages.
    pub long_term_energy: f32,
    /// Downsampled 128-point left channel waveform (`-1.0..=1.0`).
    pub waveform_left: [f32; WAVEFORM_POINTS],
    /// Downsampled 128-point right channel waveform (`-1.0..=1.0`).
    pub waveform_right: [f32; WAVEFORM_POINTS],
    /// Downsampled 128-point mono sum waveform (`-1.0..=1.0`).
    pub waveform_samples: [f32; WAVEFORM_POINTS],
    /// Monotonic frame sequence incremented by the DSP worker on each FFT hop.
    pub sequence: u64,
}

impl Default for AudioTelemetry {
    fn default() -> Self {
        Self {
            rms_total: 0.0,
            sub_bass: 0.0,
            bass: 0.0,
            vocal_energy: 0.0,
            highs: 0.0,
            voice_active: false,
            stereo_pan: 0.0,
            stereo_correlation: 0.0,
            long_term_energy: 0.0,
            waveform_left: [0.0; WAVEFORM_POINTS],
            waveform_right: [0.0; WAVEFORM_POINTS],
            waveform_samples: [0.0; WAVEFORM_POINTS],
            sequence: 0,
        }
    }
}

/// Configurable attack/release smoothing applied on the main thread when publishing [`AudioTelemetry`].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct DspSmoothingConfig {
    /// Exponential attack time constant in seconds (fast rise on transients/speech).
    pub attack_tau_secs: f32,
    /// Exponential release time constant in seconds (smooth visual decay).
    pub release_tau_secs: f32,
    /// Decay time constant (seconds) applied when playback is paused/silent.
    pub idle_decay_tau_secs: f32,
    /// Smoothing time constant (seconds) for stereo pan movement.
    pub pan_tau_secs: f32,
}

impl Default for DspSmoothingConfig {
    fn default() -> Self {
        Self {
            attack_tau_secs: 0.035,
            release_tau_secs: 0.16,
            idle_decay_tau_secs: 0.25,
            pan_tau_secs: 0.10,
        }
    }
}

impl AudioTelemetry {
    /// Blends `self` smoothly toward a fresh raw `target` snapshot using attack/release time constants.
    pub fn smooth_toward(&mut self, target: &Self, dt: f32, cfg: &DspSmoothingConfig) {
        let dt = dt.clamp(0.0, 0.25);
        self.rms_total = smooth_ar(self.rms_total, target.rms_total, dt, cfg);
        self.sub_bass = smooth_ar(self.sub_bass, target.sub_bass, dt, cfg);
        self.bass = smooth_ar(self.bass, target.bass, dt, cfg);
        self.vocal_energy = smooth_ar(self.vocal_energy, target.vocal_energy, dt, cfg);
        self.highs = smooth_ar(self.highs, target.highs, dt, cfg);
        self.voice_active = target.voice_active;

        let pan_alpha = exp_alpha(dt, cfg.pan_tau_secs);
        self.stereo_pan += (target.stereo_pan - self.stereo_pan) * pan_alpha;
        self.stereo_correlation +=
            (target.stereo_correlation - self.stereo_correlation) * pan_alpha;
        self.long_term_energy = target.long_term_energy;
        self.waveform_left = target.waveform_left;
        self.waveform_right = target.waveform_right;
        self.waveform_samples = target.waveform_samples;
        self.sequence = target.sequence;
    }

    /// Gently settles energies to zero when no audio is actively playing.
    pub fn decay_toward_silence(&mut self, dt: f32, cfg: &DspSmoothingConfig) {
        let dt = dt.clamp(0.0, 0.25);
        let alpha = exp_alpha(dt, cfg.idle_decay_tau_secs);
        let keep = 1.0 - alpha;
        self.rms_total *= keep;
        self.sub_bass *= keep;
        self.bass *= keep;
        self.vocal_energy *= keep;
        self.highs *= keep;
        self.stereo_pan *= keep;
        self.stereo_correlation *= keep;
        self.long_term_energy *= keep;
        self.voice_active = false;
        for i in 0..WAVEFORM_POINTS {
            self.waveform_left[i] *= keep;
            self.waveform_right[i] *= keep;
            self.waveform_samples[i] *= keep;
        }
    }
}

#[inline]
fn smooth_ar(current: f32, target: f32, dt: f32, cfg: &DspSmoothingConfig) -> f32 {
    let tau = if target >= current {
        cfg.attack_tau_secs
    } else {
        cfg.release_tau_secs
    };
    let alpha = exp_alpha(dt, tau);
    (current + (target - current) * alpha).clamp(0.0, 1.0)
}

#[inline]
fn exp_alpha(dt: f32, tau: f32) -> f32 {
    if tau <= 1e-5 {
        1.0
    } else {
        (1.0 - (-dt / tau).exp()).clamp(0.0, 1.0)
    }
}
