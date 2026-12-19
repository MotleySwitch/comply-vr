use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use bevy::ecs::resource::Resource;

/// Canonical internal audio sample rate (Hz) shared across decoder, master clock, and DSP tap.
pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;

/// Canonical internal audio channel count (interleaved stereo L/R).
pub const INTERNAL_CHANNELS: usize = 2;

/// High-level playback lifecycle state for the active media stream.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
#[repr(u8)]
pub enum PlaybackState {
    #[default]
    Stopped = 0,
    Loading = 1,
    Playing = 2,
    Paused = 3,
    Ended = 4,
    Error = 5,
}

impl PlaybackState {
    pub const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Loading,
            2 => Self::Playing,
            3 => Self::Paused,
            4 => Self::Ended,
            5 => Self::Error,
            _ => Self::Stopped,
        }
    }
}

struct MediaClockInner {
    played_frames: AtomicU64,
    sample_rate: AtomicU32,
    duration_us: AtomicU64,
    state: AtomicU8,
    generation: AtomicU64,
    user_gain_bits: AtomicU32,
    volume_cap_bits: AtomicU32,
    decoder_eof: AtomicBool,
}

/// Sample-accurate, lock-free hardware audio clock shared across the decoder thread,
/// CPAL audio callback, and Bevy ECS systems.
#[derive(Resource, Clone)]
pub struct MediaClock {
    inner: Arc<MediaClockInner>,
}

impl std::fmt::Debug for MediaClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaClock")
            .field("state", &self.state())
            .field("position_secs", &self.position_secs())
            .field("duration_secs", &self.duration_secs())
            .field("sample_rate", &self.sample_rate())
            .field("generation", &self.generation())
            .finish()
    }
}

impl Default for MediaClock {
    fn default() -> Self {
        Self::new(INTERNAL_SAMPLE_RATE)
    }
}

impl MediaClock {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            inner: Arc::new(MediaClockInner {
                played_frames: AtomicU64::new(0),
                sample_rate: AtomicU32::new(sample_rate.max(1)),
                duration_us: AtomicU64::new(0),
                state: AtomicU8::new(PlaybackState::Stopped as u8),
                generation: AtomicU64::new(0),
                user_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
                volume_cap_bits: AtomicU32::new(0.85_f32.to_bits()),
                decoder_eof: AtomicBool::new(false),
            }),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.inner.sample_rate.load(Ordering::Acquire).max(1)
    }

    pub fn played_frames(&self) -> u64 {
        self.inner.played_frames.load(Ordering::Acquire)
    }

    /// Advances the hardware clock by `frames` stereo frames actually rendered to audio output.
    pub fn advance_frames(&self, frames: u64) {
        self.inner.played_frames.fetch_add(frames, Ordering::AcqRel);
    }

    /// Exact presentation timestamp (PTS) in seconds derived from played hardware audio frames.
    pub fn position_secs(&self) -> f64 {
        self.played_frames() as f64 / self.sample_rate() as f64
    }

    /// Exact presentation timestamp (PTS) in microseconds.
    pub fn position_us(&self) -> u64 {
        let frames = self.played_frames() as u128;
        let rate = self.sample_rate() as u128;
        ((frames * 1_000_000) / rate) as u64
    }

    pub fn set_position_secs(&self, secs: f64) {
        let clamped = if secs.is_finite() {
            secs.max(0.0)
        } else {
            0.0
        };
        let frames = (clamped * self.sample_rate() as f64).round() as u64;
        self.inner.played_frames.store(frames, Ordering::Release);
    }

    pub fn duration_secs(&self) -> Option<f64> {
        let us = self.inner.duration_us.load(Ordering::Acquire);
        if us == 0 {
            None
        } else {
            Some(us as f64 / 1_000_000.0)
        }
    }

    pub fn set_duration_secs(&self, secs: Option<f64>) {
        let us = secs
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| (v * 1_000_000.0).round() as u64)
            .unwrap_or(0);
        self.inner.duration_us.store(us, Ordering::Release);
    }

    /// Normalized playback progress (`0.0..=1.0`), or `0.0` when duration is unknown.
    pub fn normalized_progress(&self) -> f32 {
        match self.duration_secs() {
            Some(dur) if dur > 1e-6 => (self.position_secs() / dur).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    pub fn state(&self) -> PlaybackState {
        PlaybackState::from_u8(self.inner.state.load(Ordering::Acquire))
    }

    pub fn set_state(&self, state: PlaybackState) {
        self.inner.state.store(state as u8, Ordering::Release);
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    pub fn bump_generation(&self) -> u64 {
        self.inner.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn set_user_gain(&self, gain: f32) {
        let clamped = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.inner
            .user_gain_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn user_gain(&self) -> f32 {
        f32::from_bits(self.inner.user_gain_bits.load(Ordering::Acquire))
    }

    pub fn set_volume_cap(&self, cap: f32) {
        let clamped = if cap.is_finite() {
            cap.clamp(0.0, 1.0)
        } else {
            0.85
        };
        self.inner
            .volume_cap_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn volume_cap(&self) -> f32 {
        f32::from_bits(self.inner.volume_cap_bits.load(Ordering::Acquire))
    }

    /// Effective gain ceiling enforcing `SafetyConfig.master_volume_cap`.
    pub fn effective_target_gain(&self) -> f32 {
        self.user_gain().min(self.volume_cap()).clamp(0.0, 1.0)
    }

    pub fn set_decoder_eof(&self, eof: bool) {
        self.inner.decoder_eof.store(eof, Ordering::Release);
    }

    pub fn decoder_eof(&self) -> bool {
        self.inner.decoder_eof.load(Ordering::Acquire)
    }

    /// Resets playback clock, duration, EOF marker, and state cleanly to idle (`Stopped`)
    /// for media-free open-ended sessions (`FEAT-46`).
    pub fn reset_idle(&self) {
        self.inner.played_frames.store(0, Ordering::Release);
        self.inner.duration_us.store(0, Ordering::Release);
        self.inner.decoder_eof.store(false, Ordering::Release);
        self.inner
            .state
            .store(PlaybackState::Stopped as u8, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_monotonic_and_sample_accurate_over_ten_minutes() {
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        clock.set_duration_secs(Some(600.0));
        clock.set_state(PlaybackState::Playing);

        let frames_per_callback: u64 = 480; // 10ms chunks at 48 kHz
        let total_callbacks: u64 = 60_000; // 600 seconds = 10 minutes
        let mut prev_us = 0;

        for _ in 0..total_callbacks {
            clock.advance_frames(frames_per_callback);
            let now_us = clock.position_us();
            assert!(now_us > prev_us, "MediaClock must be strictly monotonic");
            prev_us = now_us;
        }

        assert_eq!(clock.played_frames(), 28_800_000);
        assert!((clock.position_secs() - 600.0).abs() < 1e-9);
        assert_eq!(clock.position_us(), 600_000_000);
        assert!((clock.normalized_progress() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn effective_gain_never_exceeds_safety_volume_cap() {
        let clock = MediaClock::default();
        clock.set_volume_cap(0.65);
        clock.set_user_gain(1.0);
        assert!((clock.effective_target_gain() - 0.65).abs() < 1e-6);

        clock.set_user_gain(0.40);
        assert!((clock.effective_target_gain() - 0.40).abs() < 1e-6);
    }
}
