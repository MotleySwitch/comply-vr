use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use bevy::ecs::message::Message;
use bevy::ecs::resource::Resource;
use comply_media::{AuxAudioSource, INTERNAL_CHANNELS};
use fundsp::hacker32::{AudioUnit, brown, lowpass_hz, pink, sine_hz};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// Exact linear gain multiplier for `-6.0 dB` vocal sidechain ducking (`10^(-6/20)`).
pub const SPEECH_DUCK_GAIN_6DB: f32 = 0.501_187_2;

/// Hard linear ceiling (`-18.0 dB` = `10^(-18/20)`) for the opt-in whispered voice-tail echo bus
/// and `Subtle` Dual-Stream Cognitive Overload dual-tap panning.
pub const WHISPER_ECHO_MAX_GAIN: f32 = 0.125_892_54;

/// Hard linear ceiling (`-16.0 dB` = `10^(-16/20)`) for `Intense` Dual-Stream Cognitive Overload
/// dual-tap staggered stereo voice panning (`FEAT-36`).
pub const WHISPER_ECHO_DUAL_TAP_INTENSE_MAX_GAIN: f32 = 0.158_489_32;

/// Hard hearing-safe linear ceiling (`-14.0 dB` = `10^(-14/20)`) for the FEAT-45 directional
/// gaze-enforcement friction bus (detuned electrical hum + band-limited static).
pub const GAZE_FRICTION_MAX_GAIN: f32 = 0.199_526_23;

/// Hard hearing-safe linear ceiling (`-8.0 dB` = `10^(-8/20)`) for the FEAT-52 opt-in Painful
/// look-away harsh psychoacoustic aversion bus (`2.1–3.1 kHz` dissonant metallic cluster + crackle).
pub const GAZE_PAINFUL_MAX_GAIN: f32 = 0.398_107_17;

/// Staggered Left voice-echo tap delay for Dual-Stream Cognitive Overload (`320 ms`).
pub const DUAL_TAP_LEFT_DELAY_SECS: f32 = 0.320;

/// Staggered Right voice-echo tap delay for Dual-Stream Cognitive Overload (`680 ms`).
pub const DUAL_TAP_RIGHT_DELAY_SECS: f32 = 0.680;

/// Fixed 2-second mono ring capacity at 48 kHz (pre-allocated once; zero audio-thread heap allocs).
const WHISPER_ECHO_RING_LEN: usize = 96_000;

/// Number of simultaneous polyphonic one-shot chamber SFX voices (fixed stack array, zero alloc).
const MAX_SFX_VOICES: usize = 8;

/// Selectable noise bed layer synthesized in real time via `fundsp`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
#[repr(u8)]
pub enum NoiseBedMode {
    #[default]
    Off = 0,
    Pink = 1,
    Brown = 2,
}

impl NoiseBedMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Pink,
            Self::Pink => Self::Brown,
            Self::Brown => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Pink => "Pink Noise",
            Self::Brown => "Brown Noise",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Pink,
            2 => Self::Brown,
            _ => Self::Off,
        }
    }
}

/// Selectable pure-Rust binaural carrier beat preset layered cleanly beneath spoken-word media.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
#[repr(u8)]
pub enum BinauralBeatPreset {
    #[default]
    Off = 0,
    /// `200 Hz` Left / `210 Hz` Right -> gentle `10.0 Hz` Alpha relaxation carrier.
    Alpha10Hz = 1,
    /// `180 Hz` Left / `185.5 Hz` Right -> gentle `5.5 Hz` Theta trance carrier.
    Theta5_5Hz = 2,
}

impl BinauralBeatPreset {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Alpha10Hz,
            Self::Alpha10Hz => Self::Theta5_5Hz,
            Self::Theta5_5Hz => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Alpha10Hz => "Alpha (10 Hz)",
            Self::Theta5_5Hz => "Theta (5.5 Hz)",
        }
    }

    /// Returns the binaural beat frequency in Hz for optional audio-visual photic phase-lock (`FEAT-31`).
    pub const fn beat_frequency_hz(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Alpha10Hz => Some(10.0),
            Self::Theta5_5Hz => Some(5.5),
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Alpha10Hz,
            2 => Self::Theta5_5Hz,
            _ => Self::Off,
        }
    }
}

/// One-shot diegetic chamber sound effects synthesized without external audio file dependencies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChamberSfxKind {
    /// Mechanical pneumatic restraint latch (`pan` in `-1.0..=1.0`).
    HydraulicLatch { pan: f32 },
    /// Crisp air-valve release & restraint unlock (`pan` in `-1.0..=1.0`).
    HydraulicRelease { pan: f32 },
    /// Low-frequency motorized visor descent/retraction servo.
    VisorServo,
    /// Warm harmonic aftercare grounding chime (`C5 / E5 / G5`).
    AftercareChime,
    /// Volume-capped theatrical warning chirp played on Active Resistance `"OVERRIDE DENIED"`.
    OverrideDeniedChirp,
    /// Subtle spatially panned metallic restraint creak when pulling against virtual wrist cuffs.
    RestraintStrain { pan: f32, tension: f32 },
    /// Quiet (`-14 dB`) phantom metallic micro-latch click during opt-in Unreliable Reality (`FEAT-30`).
    PhantomLatchClick { pan: f32 },
    /// Soft resonant dual-octave reward bell triggered on Forced Focus Lock streak milestones (`FEAT-32`).
    FocusLockChime,
    /// Smooth `90 Hz -> 36 Hz` warm sub-bass dive + subtle lock chime on Fractionation Drops (`FEAT-34`).
    FractionationDrop,
    /// Warm harmonic triad chime (`A4 / C#5 / E5`, `<= -12 dB`) on Physical Nod confirmation (`FEAT-35`).
    ComplianceChime,
    /// Soft wellness step-transition tap/chime (`<= -16 dB`) inside the Reception Lounge wizard (`FEAT-56`).
    ReceptionStepChime,
    /// Calm ascending check-in door-unlock chord (`<= -16 dB`) upon entering the chamber (`FEAT-56`).
    ReceptionDoorUnlock,
}

/// Bevy message requesting a one-shot spatial chamber SFX on the secondary CPAL audio bus.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct ChamberSfxEvent {
    pub kind: ChamberSfxKind,
}

impl ChamberSfxEvent {
    pub const fn new(kind: ChamberSfxKind) -> Self {
        Self { kind }
    }
}

/// Live configuration for the chamber ambience bus, speech ducking, and `fundsp` entrainment synth.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ChamberAmbienceConfig {
    pub hum_enabled: bool,
    /// Baseline gain of soft chamber ventilation hum (`0.0..=0.50`).
    pub hum_gain: f32,
    /// Gain of one-shot mechanical lock-in/release & aftercare chime SFX (`0.0..=0.80`).
    pub sfx_gain: f32,
    /// When `true`, automatically ducks ambient chamber hum by `-6 dB` during speech (`voice_active`).
    pub ducking_enabled: bool,
    pub noise_mode: NoiseBedMode,
    pub binaural_preset: BinauralBeatPreset,
    /// Independent gain slider for the optional noise + binaural synth bed (`0.0..=0.60`).
    pub synth_gain: f32,
    /// Set `true` while inside an active chamber session (`LockIn` / `Conditioning` / `Awakening` / `SleepFade`).
    pub session_ambience_active: bool,
    /// Session-wide fade scalar (e.g. smoothly drops to `0.0` during `SleepFadeOut`).
    pub session_gain_scale: f32,
    /// Opt-in whispered voice-tail echo bus (`false` by default; active only in `ConditioningActive`
    /// when `UnreliableRealityMode != Off`).
    pub whisper_echo_enabled: bool,
    /// Opt-in Dual-Stream Cognitive Overload dual-tap stereo voice panning level (`FEAT-36`):
    /// `0 = Off`, `1 = Subtle (<= -18 dB)`, `2 = Intense (<= -16 dB)`.
    pub cognitive_overload_level: u8,
    /// Opt-in FEAT-45 directional look-away friction bus intensity (`0.0..=1.0`, capped `<= -14 dB` or `-8 dB` Painful).
    pub gaze_friction_level: f32,
    /// Stereo pan toward the side the subject turned away to (`-1.0` left .. `+1.0` right; `FEAT-45`).
    pub gaze_friction_pan: f32,
    /// When `true` (`FEAT-52`), switches the friction bus into harsh `2.1–3.1 kHz` psychoacoustic aversion (`<= -8 dB`).
    pub gaze_harsh_aversion: bool,
    /// Comfort starvation gain applied to soothing chamber beds while looking away in Painful mode (`1.0` normal -> `0.251` `-12 dB`).
    pub gaze_comfort_duck_gain: f32,
}

impl Default for ChamberAmbienceConfig {
    fn default() -> Self {
        Self {
            hum_enabled: true,
            hum_gain: 0.18,
            sfx_gain: 0.45,
            ducking_enabled: true,
            noise_mode: NoiseBedMode::Off,
            binaural_preset: BinauralBeatPreset::Off,
            synth_gain: 0.20,
            session_ambience_active: false,
            session_gain_scale: 1.0,
            whisper_echo_enabled: false,
            cognitive_overload_level: 0,
            gaze_friction_level: 0.0,
            gaze_friction_pan: 0.0,
            gaze_harsh_aversion: false,
            gaze_comfort_duck_gain: 1.0,
        }
    }
}

impl ChamberAmbienceConfig {
    pub fn step_synth_gain(&mut self, delta: f32) {
        if delta.is_finite() {
            self.synth_gain = (self.synth_gain + delta).clamp(0.0, 0.60);
        }
    }

    pub fn step_hum_gain(&mut self, delta: f32) {
        if delta.is_finite() {
            self.hum_gain = (self.hum_gain + delta).clamp(0.0, 0.50);
        }
    }
}

/// Lock-free atomic bridge pushing Bevy configuration & VAD state to the CPAL audio thread.
pub struct ChamberMixerControl {
    hum_gain_bits: AtomicU32,
    sfx_gain_bits: AtomicU32,
    synth_gain_bits: AtomicU32,
    session_scale_bits: AtomicU32,
    hum_enabled: AtomicBool,
    session_active: AtomicBool,
    ducking_enabled: AtomicBool,
    voice_active: AtomicBool,
    whisper_echo_enabled: AtomicBool,
    cognitive_overload_level: AtomicU8,
    gaze_friction_level_bits: AtomicU32,
    gaze_friction_pan_bits: AtomicU32,
    gaze_harsh_aversion: AtomicBool,
    gaze_comfort_duck_gain_bits: AtomicU32,
    noise_mode: AtomicU8,
    binaural_preset: AtomicU8,
    live_duck_gain_bits: AtomicU32,
}

impl Default for ChamberMixerControl {
    fn default() -> Self {
        Self::new()
    }
}

impl ChamberMixerControl {
    pub fn new() -> Self {
        let cfg = ChamberAmbienceConfig::default();
        Self {
            hum_gain_bits: AtomicU32::new(cfg.hum_gain.to_bits()),
            sfx_gain_bits: AtomicU32::new(cfg.sfx_gain.to_bits()),
            synth_gain_bits: AtomicU32::new(cfg.synth_gain.to_bits()),
            session_scale_bits: AtomicU32::new(1.0_f32.to_bits()),
            hum_enabled: AtomicBool::new(cfg.hum_enabled),
            session_active: AtomicBool::new(false),
            ducking_enabled: AtomicBool::new(cfg.ducking_enabled),
            voice_active: AtomicBool::new(false),
            whisper_echo_enabled: AtomicBool::new(cfg.whisper_echo_enabled),
            cognitive_overload_level: AtomicU8::new(cfg.cognitive_overload_level),
            gaze_friction_level_bits: AtomicU32::new(0.0_f32.to_bits()),
            gaze_friction_pan_bits: AtomicU32::new(0.0_f32.to_bits()),
            gaze_harsh_aversion: AtomicBool::new(false),
            gaze_comfort_duck_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            noise_mode: AtomicU8::new(cfg.noise_mode as u8),
            binaural_preset: AtomicU8::new(cfg.binaural_preset as u8),
            live_duck_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
        }
    }

    pub fn sync_from_config(&self, cfg: &ChamberAmbienceConfig, voice_active: bool) {
        let hum_gain = if cfg.hum_gain.is_finite() {
            cfg.hum_gain.clamp(0.0, 0.50)
        } else {
            0.0
        };
        let sfx_gain = if cfg.sfx_gain.is_finite() {
            cfg.sfx_gain.clamp(0.0, 0.80)
        } else {
            0.0
        };
        let synth_gain = if cfg.synth_gain.is_finite() {
            cfg.synth_gain.clamp(0.0, 0.60)
        } else {
            0.0
        };
        let session_scale = if cfg.session_gain_scale.is_finite() {
            cfg.session_gain_scale.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let friction_level = if cfg.gaze_friction_level.is_finite() {
            cfg.gaze_friction_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let friction_pan = if cfg.gaze_friction_pan.is_finite() {
            cfg.gaze_friction_pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let comfort_duck = if cfg.gaze_comfort_duck_gain.is_finite() {
            cfg.gaze_comfort_duck_gain.clamp(0.25, 1.0)
        } else {
            1.0
        };
        self.hum_gain_bits
            .store(hum_gain.to_bits(), Ordering::Release);
        self.sfx_gain_bits
            .store(sfx_gain.to_bits(), Ordering::Release);
        self.synth_gain_bits
            .store(synth_gain.to_bits(), Ordering::Release);
        self.session_scale_bits
            .store(session_scale.to_bits(), Ordering::Release);
        self.hum_enabled.store(cfg.hum_enabled, Ordering::Release);
        self.session_active
            .store(cfg.session_ambience_active, Ordering::Release);
        self.ducking_enabled
            .store(cfg.ducking_enabled, Ordering::Release);
        self.voice_active.store(voice_active, Ordering::Release);
        self.whisper_echo_enabled
            .store(cfg.whisper_echo_enabled, Ordering::Release);
        self.cognitive_overload_level
            .store(cfg.cognitive_overload_level.min(2), Ordering::Release);
        self.gaze_friction_level_bits
            .store(friction_level.to_bits(), Ordering::Release);
        self.gaze_friction_pan_bits
            .store(friction_pan.to_bits(), Ordering::Release);
        self.gaze_harsh_aversion
            .store(cfg.gaze_harsh_aversion, Ordering::Release);
        self.gaze_comfort_duck_gain_bits
            .store(comfort_duck.to_bits(), Ordering::Release);
        self.noise_mode
            .store(cfg.noise_mode as u8, Ordering::Release);
        self.binaural_preset
            .store(cfg.binaural_preset as u8, Ordering::Release);
    }

    pub fn live_duck_gain(&self) -> f32 {
        f32::from_bits(self.live_duck_gain_bits.load(Ordering::Acquire))
    }
}

#[derive(Clone, Copy)]
struct SfxVoice {
    kind: ChamberSfxKind,
    sample_idx: u32,
    duration_samples: u32,
    phase_a: f32,
    phase_b: f32,
    phase_c: f32,
    rng_state: u32,
    active: bool,
}

impl Default for SfxVoice {
    fn default() -> Self {
        Self {
            kind: ChamberSfxKind::VisorServo,
            sample_idx: 0,
            duration_samples: 0,
            phase_a: 0.0,
            phase_b: 0.0,
            phase_c: 0.0,
            rng_state: 0x1234_5678,
            active: false,
        }
    }
}

impl SfxVoice {
    fn trigger(&mut self, kind: ChamberSfxKind, sample_rate: f32, seed: u32) {
        self.kind = kind;
        self.sample_idx = 0;
        self.phase_a = 0.0;
        self.phase_b = 0.0;
        self.phase_c = 0.0;
        self.rng_state = seed.max(1);
        let dur_secs = match kind {
            ChamberSfxKind::HydraulicLatch { .. } => 0.22,
            ChamberSfxKind::HydraulicRelease { .. } => 0.26,
            ChamberSfxKind::VisorServo => 0.55,
            ChamberSfxKind::AftercareChime => 1.85,
            ChamberSfxKind::OverrideDeniedChirp => 0.26,
            ChamberSfxKind::RestraintStrain { .. } => 0.24,
            ChamberSfxKind::PhantomLatchClick { .. } => 0.14,
            ChamberSfxKind::FocusLockChime => 0.68,
            ChamberSfxKind::FractionationDrop => 2.40,
            ChamberSfxKind::ComplianceChime => 0.85,
            ChamberSfxKind::ReceptionStepChime => 0.28,
            ChamberSfxKind::ReceptionDoorUnlock => 0.72,
        };
        self.duration_samples = (dur_secs * sample_rate).round() as u32;
        self.active = true;
    }

    #[inline]
    fn next_white(&mut self) -> f32 {
        // Fast allocation-free xorshift32 noise for pneumatic bursts.
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
    }

    #[inline]
    fn tick(&mut self, sample_rate: f32) -> (f32, f32) {
        if !self.active || self.sample_idx >= self.duration_samples {
            self.active = false;
            return (0.0, 0.0);
        }

        let t = self.sample_idx as f32 / sample_rate;
        let norm = self.sample_idx as f32 / self.duration_samples.max(1) as f32;
        self.sample_idx += 1;

        match self.kind {
            ChamberSfxKind::HydraulicLatch { pan } => {
                // Pneumatic hiss + crisp descending mechanical lock click.
                let hiss_env = (-t * 24.0).exp() * (t * 160.0).min(1.0);
                let hiss = self.next_white() * hiss_env * 0.24;

                let click_freq = 440.0 * (-t * 36.0).exp() + 115.0;
                self.phase_a = (self.phase_a + TAU * click_freq / sample_rate) % TAU;
                let click_env = (-t * 38.0).exp();
                let click = self.phase_a.sin() * click_env * 0.65;

                // Subtle low mechanical seat thump.
                self.phase_b = (self.phase_b + TAU * 68.0 / sample_rate) % TAU;
                let thump = self.phase_b.sin() * (-t * 22.0).exp() * 0.35;

                let mono = (hiss + click + thump) * (1.0 - norm).min(1.0);
                pan_stereo(mono, pan)
            }
            ChamberSfxKind::HydraulicRelease { pan } => {
                // Crisp depressurization burst + lighter upward unlock click.
                let hiss_env = (-t * 14.0).exp() * (t * 110.0).min(1.0);
                let hiss = self.next_white() * hiss_env * 0.28;

                let unlock_freq = 240.0 + 360.0 * (1.0 - (-t * 28.0).exp());
                self.phase_a = (self.phase_a + TAU * unlock_freq / sample_rate) % TAU;
                let click = self.phase_a.sin() * (-t * 32.0).exp() * 0.48;

                let mono = (hiss + click) * (1.0 - norm).min(1.0);
                pan_stereo(mono, pan)
            }
            ChamberSfxKind::VisorServo => {
                // Smooth damped motorized hum (soft fade in/out, zero harshness).
                let env = (norm * std::f32::consts::PI).sin();
                let freq = 92.0 + 18.0 * norm;
                self.phase_a = (self.phase_a + TAU * freq / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * (freq * 2.0) / sample_rate) % TAU;
                let sig = (self.phase_a.sin() * 0.65 + self.phase_b.sin() * 0.20) * env * 0.24;
                (sig, sig)
            }
            ChamberSfxKind::AftercareChime => {
                // Warm harmonic C-major triad bell (C5=523.25, E5=659.25, G5=783.99 Hz).
                let attack = (t * 90.0).min(1.0);
                let decay_a = (-t * 2.1).exp();
                let decay_b = (-t * 2.5).exp();
                let decay_c = (-t * 3.0).exp();
                self.phase_a = (self.phase_a + TAU * 523.25 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 659.25 / sample_rate) % TAU;
                self.phase_c = (self.phase_c + TAU * 783.99 / sample_rate) % TAU;

                let l = attack
                    * (self.phase_a.sin() * decay_a * 0.34
                        + self.phase_b.sin() * decay_b * 0.24
                        + self.phase_c.sin() * decay_c * 0.16);
                let r = attack
                    * (self.phase_a.sin() * decay_a * 0.34
                        + (self.phase_b + 0.15).sin() * decay_b * 0.24
                        + (self.phase_c - 0.15).sin() * decay_c * 0.16);
                (l, r)
            }
            ChamberSfxKind::OverrideDeniedChirp => {
                // Volume-capped crisp dual-beep denial chirp (820 Hz -> 520 Hz, <= 0.26 peak so voice stays clear).
                let in_beep_1 = t < 0.085;
                let in_beep_2 = (0.115..0.235).contains(&t);
                let (freq, local_t) = if in_beep_1 {
                    (820.0, t)
                } else if in_beep_2 {
                    (520.0, t - 0.115)
                } else {
                    return (0.0, 0.0);
                };
                self.phase_a = (self.phase_a + TAU * freq / sample_rate) % TAU;
                let env = (local_t * 140.0).min(1.0) * (-local_t * 18.0).exp();
                let sig = self.phase_a.sin() * env * 0.26;
                (sig, sig)
            }
            ChamberSfxKind::RestraintStrain { pan, tension } => {
                // Subtle metallic tension creak scaled gently by pull tension (never masks speech).
                let amp = tension.clamp(0.1, 1.0) * 0.22;
                let env = (t * 95.0).min(1.0) * (-t * 13.0).exp();
                let f1 = 195.0 + 45.0 * tension;
                let f2 = 311.0 + 62.0 * tension;
                self.phase_a = (self.phase_a + TAU * f1 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * f2 / sample_rate) % TAU;
                let creak = (self.phase_a.sin() * 0.55
                    + self.phase_b.sin() * 0.35
                    + self.next_white() * 0.12)
                    * env
                    * amp;
                pan_stereo(creak, pan)
            }
            ChamberSfxKind::PhantomLatchClick { pan } => {
                // Quiet (-14 dB ~ 0.19 peak) crisp metallic micro-latch click behind one wrist.
                let click_env = (t * 280.0).min(1.0) * (-t * 42.0).exp();
                let body_env = (t * 160.0).min(1.0) * (-t * 24.0).exp();
                self.phase_a = (self.phase_a + TAU * 1_680.0 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 420.0 / sample_rate) % TAU;
                let sig = (self.phase_a.sin() * 0.48 + self.next_white() * 0.28) * click_env * 0.19
                    + self.phase_b.sin() * body_env * 0.11;
                pan_stereo(sig, pan)
            }
            ChamberSfxKind::FocusLockChime => {
                // Soft warm harmonic bell (528 Hz + 1056 Hz) capped <= -15 dB for streak rewards.
                let attack = (t * 90.0).min(1.0);
                let decay = (-t * 5.2).exp();
                let env = attack * decay * (1.0 - norm).min(1.0);
                self.phase_a = (self.phase_a + TAU * 528.0 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 1_056.0 / sample_rate) % TAU;
                let sig = (self.phase_a.sin() * 0.78 + self.phase_b.sin() * 0.22) * env * 0.16;
                (sig, sig)
            }
            ChamberSfxKind::FractionationDrop => {
                // Smooth 90 Hz -> 36 Hz warm sub-bass dive + crisp initial lock chime (<= -10 dB peak).
                let sub_freq = 36.0 + 54.0 * (-t * 1.45).exp();
                self.phase_a = (self.phase_a + TAU * sub_freq / sample_rate) % TAU;
                let sub_env = (t * 6.0).min(1.0) * (1.0 - norm).powf(1.25);
                let sub = self.phase_a.sin() * sub_env * 0.24;

                self.phase_b = (self.phase_b + TAU * 396.0 / sample_rate) % TAU;
                let chime_env = (t * 80.0).min(1.0) * (-t * 6.5).exp();
                let chime = self.phase_b.sin() * chime_env * 0.08;

                let sig = (sub + chime).clamp(-0.30, 0.30);
                (sig, sig)
            }
            ChamberSfxKind::ComplianceChime => {
                // Warm harmonic major triad (440 Hz / 554.37 Hz / 659.25 Hz), capped <= -12 dB.
                let attack = (t * 85.0).min(1.0);
                let decay = (-t * 4.2).exp();
                let env = attack * decay * (1.0 - norm).min(1.0);
                self.phase_a = (self.phase_a + TAU * 440.0 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 554.37 / sample_rate) % TAU;
                self.phase_c = (self.phase_c + TAU * 659.25 / sample_rate) % TAU;
                let sig = (self.phase_a.sin() * 0.50
                    + self.phase_b.sin() * 0.30
                    + self.phase_c.sin() * 0.20)
                    * env
                    * 0.22;
                (sig, sig)
            }
            ChamberSfxKind::ReceptionStepChime => {
                // Soft warm wellness two-partial step chime (G4 392 Hz + D5 587.33 Hz), strictly <= -16 dB.
                let attack = (t * 80.0).min(1.0);
                let decay = (-t * 10.5).exp();
                let env = attack * decay * (1.0 - norm).min(1.0);
                self.phase_a = (self.phase_a + TAU * 392.0 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 587.33 / sample_rate) % TAU;
                let sig = ((self.phase_a.sin() * 0.68 + self.phase_b.sin() * 0.32) * env * 0.14)
                    .clamp(-0.15, 0.15);
                (sig, sig)
            }
            ChamberSfxKind::ReceptionDoorUnlock => {
                // Calm ascending corridor unlock chord (C5 -> E5 -> G5 + subtle air release), strictly <= -16 dB.
                let t2 = (t - 0.06).max(0.0);
                let t3 = (t - 0.12).max(0.0);
                let env1 = (t * 75.0).min(1.0) * (-t * 4.8).exp();
                let env2 = if t >= 0.06 {
                    (t2 * 75.0).min(1.0) * (-t2 * 5.0).exp()
                } else {
                    0.0
                };
                let env3 = if t >= 0.12 {
                    (t3 * 75.0).min(1.0) * (-t3 * 5.2).exp()
                } else {
                    0.0
                };
                let hiss = self.next_white() * (t * 120.0).min(1.0) * (-t * 26.0).exp() * 0.02;
                self.phase_a = (self.phase_a + TAU * 523.25 / sample_rate) % TAU;
                self.phase_b = (self.phase_b + TAU * 659.25 / sample_rate) % TAU;
                self.phase_c = (self.phase_c + TAU * 783.99 / sample_rate) % TAU;
                let tail = (1.0 - norm).min(1.0);
                let core = (self.phase_a.sin() * env1 * 0.45
                    + self.phase_b.sin() * env2 * 0.35
                    + self.phase_c.sin() * env3 * 0.28)
                    * 0.14
                    + hiss;
                let l = (core * tail).clamp(-0.15, 0.15);
                let r = ((core + (self.phase_c - self.phase_b).sin() * 0.008 * env3) * tail)
                    .clamp(-0.15, 0.15);
                (l, r)
            }
        }
    }
}

#[inline]
fn pan_stereo(mono: f32, pan: f32) -> (f32, f32) {
    let p = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let angle = (p + 1.0) * std::f32::consts::FRAC_PI_4;
    (mono * angle.cos(), mono * angle.sin())
}

/// Zero-allocation, RAM-only whispered voice-tail echo bus (`FEAT-30`).
///
/// Captures mono dry speech into a fixed 2-second ring buffer during `voice_active == true`.
/// On a speech falling edge (`voice_active: true -> false`) after `>= 0.8s` of speech, replays the
/// captured `1.4s` vocal tail through a warm `350 Hz..2.4 kHz` band-pass filter strictly capped at
/// `<= -18 dB` (`WHISPER_ECHO_MAX_GAIN`) with slow stereo pan drift behind alternating ears.
pub struct WhisperEchoProcessor {
    ring: Vec<f32>,
    write_idx: usize,
    sample_rate: f32,
    dt: f32,
    // Precomputed filter, envelope, and delay constants (avoid per-sample exp() on audio thread).
    single_env_alpha: f32,
    single_a_hp: f32,
    single_a_lp: f32,
    single_fade_in_frames: f32,
    single_fade_out_frames: f32,
    dual_gate_attack_alpha: f32,
    dual_gate_release_alpha: f32,
    dual_env_alpha: f32,
    dual_delay_l: usize,
    dual_delay_r: usize,
    dual_a_hp: f32,
    dual_a_lp: f32,
    was_voice_active: bool,
    speech_frames: usize,
    playing: bool,
    read_idx: usize,
    play_pos: usize,
    play_len: usize,
    cooldown_frames: usize,
    ear_side: f32,
    pan_phase: f32,
    enable_env: f32,
    // 1-pole HP (350 Hz) + LP (2.4 kHz) filter states for single-tap whisper tail
    hp_prev_in: f32,
    hp_prev_out: f32,
    lp_prev_out: f32,
    // Pre-allocated continuous dual-tap delay ring for FEAT-36 (320 ms Left / 680 ms Right).
    dual_ring: Vec<f32>,
    dual_write_idx: usize,
    dual_block_cursor: usize,
    dual_voice_gate: f32,
    dual_env: f32,
    dual_pan_phase: f32,
    // Independent 600–3200 Hz warm whisper bandpass filter states for Left & Right taps.
    dual_l_hp_in: f32,
    dual_l_hp_out: f32,
    dual_l_lp_out: f32,
    dual_r_hp_in: f32,
    dual_r_hp_out: f32,
    dual_r_lp_out: f32,
}

impl WhisperEchoProcessor {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let dt = 1.0 / sr;
        let single_rc_hp = 1.0 / (TAU * 350.0);
        let dual_rc_hp = 1.0 / (TAU * 600.0);
        Self {
            ring: vec![0.0_f32; WHISPER_ECHO_RING_LEN],
            write_idx: 0,
            sample_rate: sr,
            dt,
            single_env_alpha: 1.0 - (-1.0 / (0.025 * sr)).exp(),
            single_a_hp: single_rc_hp / (single_rc_hp + dt),
            single_a_lp: 1.0 - (-TAU * 2_400.0 * dt).exp(),
            single_fade_in_frames: (sr * 0.12).max(1.0),
            single_fade_out_frames: (sr * 0.26).max(1.0),
            dual_gate_attack_alpha: 1.0 - (-1.0 / (0.015 * sr)).exp(),
            dual_gate_release_alpha: 1.0 - (-1.0 / (0.080 * sr)).exp(),
            dual_env_alpha: 1.0 - (-1.0 / (0.020 * sr)).exp(),
            dual_delay_l: ((sr * DUAL_TAP_LEFT_DELAY_SECS).round() as usize)
                .clamp(1, WHISPER_ECHO_RING_LEN - 2),
            dual_delay_r: ((sr * DUAL_TAP_RIGHT_DELAY_SECS).round() as usize)
                .clamp(1, WHISPER_ECHO_RING_LEN - 2),
            dual_a_hp: dual_rc_hp / (dual_rc_hp + dt),
            dual_a_lp: 1.0 - (-TAU * 3_200.0 * dt).exp(),
            was_voice_active: false,
            speech_frames: 0,
            playing: false,
            read_idx: 0,
            play_pos: 0,
            play_len: 0,
            cooldown_frames: 0,
            ear_side: -1.0,
            pan_phase: 0.0,
            enable_env: 0.0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            lp_prev_out: 0.0,
            dual_ring: vec![0.0_f32; WHISPER_ECHO_RING_LEN],
            dual_write_idx: 0,
            dual_block_cursor: 0,
            dual_voice_gate: 0.0,
            dual_env: 0.0,
            dual_pan_phase: 0.0,
            dual_l_hp_in: 0.0,
            dual_l_hp_out: 0.0,
            dual_l_lp_out: 0.0,
            dual_r_hp_in: 0.0,
            dual_r_hp_out: 0.0,
            dual_r_lp_out: 0.0,
        }
    }

    /// Captures dry stereo frames into the fixed ring buffer (strictly allocation-free).
    pub fn observe_dry_stereo(&mut self, dry: &[f32], voice_active: bool, enabled: bool) {
        if !enabled {
            self.was_voice_active = false;
            self.speech_frames = 0;
            return;
        }
        let min_speech = (self.sample_rate * 0.80) as usize;
        let tail_len = ((self.sample_rate * 1.40) as usize).min(WHISPER_ECHO_RING_LEN - 64);

        for frame in dry.chunks_exact(INTERNAL_CHANNELS) {
            // Freeze ring writes while actively playing back a captured tail so overlapping speech
            // cannot overwrite unread tail samples.
            if voice_active && !self.playing {
                let mono = ((frame[0] + frame[1]) * 0.5).clamp(-1.0, 1.0);
                self.ring[self.write_idx] = mono;
                self.write_idx = (self.write_idx + 1) % WHISPER_ECHO_RING_LEN;
                self.speech_frames = self.speech_frames.saturating_add(1);
            }
            if self.cooldown_frames > 0 {
                self.cooldown_frames -= 1;
            }
        }

        // Trigger whispered echo strictly on `voice_active: true -> false` after >= 0.8s phrase.
        if self.was_voice_active && !voice_active {
            if !self.playing && self.cooldown_frames == 0 && self.speech_frames >= min_speech {
                let captured = self.speech_frames.min(tail_len);
                self.read_idx =
                    (self.write_idx + WHISPER_ECHO_RING_LEN - captured) % WHISPER_ECHO_RING_LEN;
                self.play_pos = 0;
                self.play_len = captured;
                self.playing = true;
                self.ear_side = -self.ear_side;
                self.pan_phase = 0.0;
                self.cooldown_frames = (self.sample_rate * 4.5) as usize;
            }
            self.speech_frames = 0;
        }
        self.was_voice_active = voice_active;
    }

    /// Captures dry stereo frames into the pre-allocated dual-tap delay ring for `FEAT-36`
    /// (strictly allocation-free; softly voice-gated so silent passages don't smear chamber hum).
    pub fn observe_dry_stereo_dual(&mut self, dry: &[f32], voice_active: bool, dual_level: u8) {
        let active = dual_level > 0;
        if !active && self.dual_env <= 1e-4 && self.dual_voice_gate <= 1e-5 {
            self.dual_voice_gate = 0.0;
            return;
        }
        let frames = dry.len() / INTERNAL_CHANNELS;
        let gate_target = if active && voice_active { 1.0 } else { 0.0 };
        let gate_alpha = if gate_target > self.dual_voice_gate {
            self.dual_gate_attack_alpha
        } else {
            self.dual_gate_release_alpha
        };

        for frame in dry.chunks_exact(INTERNAL_CHANNELS) {
            self.dual_voice_gate += (gate_target - self.dual_voice_gate) * gate_alpha;
            let sample = if active {
                ((frame[0] + frame[1]) * 0.5).clamp(-1.0, 1.0) * self.dual_voice_gate
            } else {
                0.0
            };
            self.dual_ring[self.dual_write_idx] = sample;
            self.dual_write_idx = (self.dual_write_idx + 1) % WHISPER_ECHO_RING_LEN;
        }
        let span = frames.min(WHISPER_ECHO_RING_LEN - 1);
        self.dual_block_cursor =
            (self.dual_write_idx + WHISPER_ECHO_RING_LEN - span) % WHISPER_ECHO_RING_LEN;
    }

    /// Renders one stereo frame of staggered dual-tap voice panning (`Left: 320 ms`, `Right: 680 ms`)
    /// through independent `600–3200 Hz` warm whisper bandpass filters and slow `0.18 Hz` cross-head
    /// panning. Strictly capped at `<= -18 dB` (`Subtle`) or `<= -16 dB` (`Intense`) and silenced
    /// cleanly within `<= 150 ms` on pause, sleep fade, or emergency eject.
    #[inline]
    pub fn tick_dual(&mut self, dual_level: u8, session_scale: f32) -> (f32, f32) {
        let active = dual_level > 0;
        if !active && self.dual_env <= 1e-4 {
            self.dual_env = 0.0;
            return (0.0, 0.0);
        }
        let target_env = if active {
            session_scale.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.dual_env += (target_env - self.dual_env) * self.dual_env_alpha;

        let cur = self.dual_block_cursor;
        self.dual_block_cursor = (self.dual_block_cursor + 1) % WHISPER_ECHO_RING_LEN;

        if self.dual_env <= 1e-4 {
            if !active {
                self.dual_env = 0.0;
            }
            return (0.0, 0.0);
        }

        let raw_l = self.dual_ring
            [(cur + WHISPER_ECHO_RING_LEN - self.dual_delay_l) % WHISPER_ECHO_RING_LEN];
        let raw_r = self.dual_ring
            [(cur + WHISPER_ECHO_RING_LEN - self.dual_delay_r) % WHISPER_ECHO_RING_LEN];

        // Warm whisper bandpass (600 Hz HPF -> 3200 Hz LPF) independently per tap.
        let l_hp = self.dual_a_hp * (self.dual_l_hp_out + raw_l - self.dual_l_hp_in);
        self.dual_l_hp_in = raw_l;
        self.dual_l_hp_out = l_hp;
        let l_bp = self.dual_l_lp_out + self.dual_a_lp * (l_hp - self.dual_l_lp_out);
        self.dual_l_lp_out = l_bp;

        let r_hp = self.dual_a_hp * (self.dual_r_hp_out + raw_r - self.dual_r_hp_in);
        self.dual_r_hp_in = raw_r;
        self.dual_r_hp_out = r_hp;
        let r_bp = self.dual_r_lp_out + self.dual_a_lp * (r_hp - self.dual_r_lp_out);
        self.dual_r_lp_out = r_bp;

        // Slow 0.18 Hz cross-head stereo panning keeping Left and Right taps gently opposing.
        self.dual_pan_phase = (self.dual_pan_phase + TAU * 0.18 * self.dt).rem_euclid(TAU);
        let drift = 0.24 * self.dual_pan_phase.sin();
        let pan_l = (-0.74 + drift).clamp(-0.92, -0.45);
        let pan_r = (0.74 - drift).clamp(0.45, 0.92);

        let max_gain = if dual_level >= 2 {
            WHISPER_ECHO_DUAL_TAP_INTENSE_MAX_GAIN
        } else {
            WHISPER_ECHO_MAX_GAIN
        };

        let (ll, lr) = pan_stereo(l_bp * self.dual_env * max_gain, pan_l);
        let (rl, rr) = pan_stereo(r_bp * self.dual_env * max_gain, pan_r);
        (
            (ll + rl).clamp(-max_gain, max_gain),
            (lr + rr).clamp(-max_gain, max_gain),
        )
    }

    #[inline]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Renders one stereo whispered echo frame (allocation-free, peak strictly `<= WHISPER_ECHO_MAX_GAIN`).
    #[inline]
    pub fn tick(&mut self, enabled: bool, session_scale: f32) -> (f32, f32) {
        if !enabled && self.enable_env <= 1e-5 && !self.playing {
            self.enable_env = 0.0;
            return (0.0, 0.0);
        }
        let target_env = if enabled {
            session_scale.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.enable_env += (target_env - self.enable_env) * self.single_env_alpha;

        if !self.playing || self.enable_env <= 1e-5 {
            if !enabled && self.enable_env <= 1e-5 {
                self.playing = false;
                self.enable_env = 0.0;
            }
            return (0.0, 0.0);
        }

        if self.play_pos >= self.play_len {
            self.playing = false;
            return (0.0, 0.0);
        }

        let raw = self.ring[self.read_idx];
        self.read_idx = (self.read_idx + 1) % WHISPER_ECHO_RING_LEN;

        // Warm whisper band-pass: 1-pole HPF at 350 Hz -> 1-pole LPF at 2.4 kHz.
        let hp = self.single_a_hp * (self.hp_prev_out + raw - self.hp_prev_in);
        self.hp_prev_in = raw;
        self.hp_prev_out = hp;

        let bp = self.lp_prev_out + self.single_a_lp * (hp - self.lp_prev_out);
        self.lp_prev_out = bp;

        // Smooth 120ms fade-in and 260ms fade-out window.
        let rem = (self.play_len.saturating_sub(self.play_pos)) as f32;
        let win = (self.play_pos as f32 / self.single_fade_in_frames)
            .min(rem / self.single_fade_out_frames)
            .clamp(0.0, 1.0);
        self.play_pos += 1;

        // Slow stereo pan drift behind one ear (`±0.45..±0.85`).
        self.pan_phase += TAU * 0.28 * self.dt;
        let pan = (self.ear_side * (0.62 + 0.22 * self.pan_phase.sin())).clamp(-0.90, 0.90);

        let scaled = (bp * win * self.enable_env * WHISPER_ECHO_MAX_GAIN)
            .clamp(-WHISPER_ECHO_MAX_GAIN, WHISPER_ECHO_MAX_GAIN);
        pan_stereo(scaled, pan)
    }
}

/// Real-time, zero-allocation `fundsp` chamber ambience, `-6 dB` speech-ducked hum, mechanical SFX,
/// whispered voice-tail echo bus, and optional binaural/noise entrainment synth mixed directly into
/// the CPAL 48 kHz output callback.
pub struct ChamberAudioMixer {
    control: Arc<ChamberMixerControl>,
    sfx_consumer: HeapCons<ChamberSfxKind>,
    sample_rate: f32,
    duck_attack_alpha: f32,
    duck_release_alpha: f32,
    env_alpha: f32,

    // fundsp DSP units (boxed once at initialization, zero runtime allocation)
    hum_noise_l: Box<dyn AudioUnit>,
    hum_noise_r: Box<dyn AudioUnit>,
    hum_drone_a: Box<dyn AudioUnit>,
    hum_drone_b: Box<dyn AudioUnit>,
    pink_l: Box<dyn AudioUnit>,
    pink_r: Box<dyn AudioUnit>,
    brown_l: Box<dyn AudioUnit>,
    brown_r: Box<dyn AudioUnit>,
    alpha_l: Box<dyn AudioUnit>,
    alpha_r: Box<dyn AudioUnit>,
    theta_l: Box<dyn AudioUnit>,
    theta_r: Box<dyn AudioUnit>,

    // Smoothed live envelopes
    duck_gain: f32,
    hum_env: f32,
    pink_env: f32,
    brown_env: f32,
    alpha_env: f32,
    theta_env: f32,

    // One-shot polyphonic SFX voices
    voices: [SfxVoice; MAX_SFX_VOICES],
    voice_cursor: usize,
    rng_seed: u32,
    whisper_echo: WhisperEchoProcessor,

    // Zero-alloc directional gaze-enforcement friction & Painful harsh aversion bus (FEAT-45 / FEAT-52)
    friction_attack_alpha: f32,
    friction_release_alpha: f32,
    friction_env: f32,
    friction_phase_a: f32,
    friction_phase_b: f32,
    friction_phase_c: f32,
    friction_lfo_phase: f32,
    friction_hp_alpha: f32,
    friction_lp_alpha: f32,
    friction_hp_in: f32,
    friction_hp_out: f32,
    friction_lp_out: f32,
    harsh_hp_alpha: f32,
    harsh_lp_alpha: f32,
    harsh_hp_in: f32,
    harsh_hp_out: f32,
    harsh_lp_out: f32,
    comfort_duck_smooth: f32,
}

impl ChamberAudioMixer {
    pub fn create_pair(
        sample_rate: u32,
    ) -> (Self, Arc<ChamberMixerControl>, HeapProd<ChamberSfxKind>) {
        let control = Arc::new(ChamberMixerControl::new());
        let (sfx_prod, sfx_cons) = HeapRb::<ChamberSfxKind>::new(32).split();
        let mixer = Self::new(Arc::clone(&control), sfx_cons, sample_rate);
        (mixer, control, sfx_prod)
    }

    pub fn new(
        control: Arc<ChamberMixerControl>,
        sfx_consumer: HeapCons<ChamberSfxKind>,
        sample_rate: u32,
    ) -> Self {
        let sr = sample_rate.max(8_000) as f64;

        let make_unit = |mut unit: Box<dyn AudioUnit>| {
            unit.set_sample_rate(sr);
            unit.reset();
            unit
        };

        let hum_noise_l = make_unit(Box::new(brown() >> lowpass_hz(140.0, 0.7)));
        let hum_noise_r = make_unit(Box::new(brown() >> lowpass_hz(148.0, 0.7)));
        let hum_drone_a = make_unit(Box::new(sine_hz(58.0)));
        let hum_drone_b = make_unit(Box::new(sine_hz(116.0)));

        let pink_l = make_unit(Box::new(pink() >> lowpass_hz(6_200.0, 0.7)));
        let pink_r = make_unit(Box::new(pink() >> lowpass_hz(6_200.0, 0.7)));
        let brown_l = make_unit(Box::new(brown() >> lowpass_hz(1_600.0, 0.7)));
        let brown_r = make_unit(Box::new(brown() >> lowpass_hz(1_600.0, 0.7)));

        let alpha_l = make_unit(Box::new(sine_hz(200.0)));
        let alpha_r = make_unit(Box::new(sine_hz(210.0)));
        let theta_l = make_unit(Box::new(sine_hz(180.0)));
        let theta_r = make_unit(Box::new(sine_hz(185.5)));

        let sr_f32 = sr as f32;
        let fr_dt = 1.0 / sr_f32;
        let fr_rc_hp = 1.0 / (TAU * 900.0);
        let harsh_rc_hp = 1.0 / (TAU * 1_200.0);
        Self {
            control,
            sfx_consumer,
            sample_rate: sr_f32,
            duck_attack_alpha: 1.0 - (-1.0 / (0.045 * sr_f32)).exp(), // 45ms fast attack
            duck_release_alpha: 1.0 - (-1.0 / (0.350 * sr_f32)).exp(), // 350ms gentle swell
            env_alpha: 1.0 - (-1.0 / (0.035 * sr_f32)).exp(),         // 35ms click-free fade
            hum_noise_l,
            hum_noise_r,
            hum_drone_a,
            hum_drone_b,
            pink_l,
            pink_r,
            brown_l,
            brown_r,
            alpha_l,
            alpha_r,
            theta_l,
            theta_r,
            duck_gain: 1.0,
            hum_env: 0.0,
            pink_env: 0.0,
            brown_env: 0.0,
            alpha_env: 0.0,
            theta_env: 0.0,
            voices: [SfxVoice::default(); MAX_SFX_VOICES],
            voice_cursor: 0,
            rng_seed: 0xC0FF_EE42,
            whisper_echo: WhisperEchoProcessor::new(sample_rate),
            friction_attack_alpha: 1.0 - (-1.0 / (0.045 * sr_f32)).exp(),
            friction_release_alpha: 1.0 - (-1.0 / (0.020 * sr_f32)).exp(),
            friction_env: 0.0,
            friction_phase_a: 0.0,
            friction_phase_b: 0.0,
            friction_phase_c: 0.0,
            friction_lfo_phase: 0.0,
            friction_hp_alpha: fr_rc_hp / (fr_rc_hp + fr_dt),
            friction_lp_alpha: 1.0 - (-TAU * 3_400.0 * fr_dt).exp(),
            friction_hp_in: 0.0,
            friction_hp_out: 0.0,
            friction_lp_out: 0.0,
            harsh_hp_alpha: harsh_rc_hp / (harsh_rc_hp + fr_dt),
            harsh_lp_alpha: 1.0 - (-TAU * 4_200.0 * fr_dt).exp(),
            harsh_hp_in: 0.0,
            harsh_hp_out: 0.0,
            harsh_lp_out: 0.0,
            comfort_duck_smooth: 1.0,
        }
    }

    #[inline]
    fn tick_friction_bus(&mut self, target_env: f32, pan: f32, harsh: bool) -> (f32, f32) {
        let alpha = if target_env > self.friction_env {
            self.friction_attack_alpha
        } else {
            self.friction_release_alpha
        };
        self.friction_env += (target_env - self.friction_env) * alpha;
        if target_env == 0.0 && self.friction_env < 1e-4 {
            self.friction_env = 0.0;
        }
        if self.friction_env <= 1e-5 {
            return (0.0, 0.0);
        }

        // Xorshift PRNG white noise (zero audio-thread allocations).
        let mut x = self.rng_seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_seed = x.max(1);
        let white = ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0;

        let inv_sr = 1.0 / self.sample_rate;
        if harsh {
            // Dissonant metallic cluster (2180 Hz, 2315 Hz, 3090 Hz) in peak sensitivity band + jagged ~32 Hz AM.
            self.friction_phase_a = (self.friction_phase_a + TAU * 2_180.0 * inv_sr) % TAU;
            self.friction_phase_b = (self.friction_phase_b + TAU * 2_315.0 * inv_sr) % TAU;
            self.friction_phase_c = (self.friction_phase_c + TAU * 3_090.0 * inv_sr) % TAU;
            self.friction_lfo_phase = (self.friction_lfo_phase + TAU * 32.0 * inv_sr) % TAU;
            let cluster = self.friction_phase_a.sin() * 0.40
                + self.friction_phase_b.sin() * 0.34
                + self.friction_phase_c.sin() * 0.26;
            let rough_wave = (self.friction_lfo_phase.sin()
                + 0.35 * (3.0 * self.friction_lfo_phase).sin())
            .clamp(-1.0, 1.0);
            let rough_am = 0.45 + 0.55 * (0.5 + 0.5 * rough_wave);

            // Band-limited (1.2 kHz .. 4.2 kHz) gritty static crackle.
            let hp = self.harsh_hp_alpha * (self.harsh_hp_out + white - self.harsh_hp_in);
            self.harsh_hp_in = white;
            self.harsh_hp_out = hp;
            let bp = self.harsh_lp_out + self.harsh_lp_alpha * (hp - self.harsh_lp_out);
            self.harsh_lp_out = bp;

            let mono = (cluster * rough_am * 0.76 + bp.clamp(-1.0, 1.0) * 0.24)
                * self.friction_env
                * GAZE_PAINFUL_MAX_GAIN;
            let hard_pan = (pan * 1.15).clamp(-1.0, 1.0);
            let (l, r) = pan_stereo(mono, hard_pan);
            return (
                l.clamp(-GAZE_PAINFUL_MAX_GAIN, GAZE_PAINFUL_MAX_GAIN),
                r.clamp(-GAZE_PAINFUL_MAX_GAIN, GAZE_PAINFUL_MAX_GAIN),
            );
        }

        // Standard FEAT-45 detuned electrical hum (110.0 Hz, 113.7 Hz beat, 227.3 Hz harmonic).
        self.friction_phase_a = (self.friction_phase_a + TAU * 110.0 * inv_sr) % TAU;
        self.friction_phase_b = (self.friction_phase_b + TAU * 113.7 * inv_sr) % TAU;
        self.friction_phase_c = (self.friction_phase_c + TAU * 227.3 * inv_sr) % TAU;
        let hum = self.friction_phase_a.sin() * 0.42
            + self.friction_phase_b.sin() * 0.35
            + self.friction_phase_c.sin() * 0.23;

        // Band-limited (900 Hz .. 3400 Hz) static texture, zero allocation.
        let hp = self.friction_hp_alpha * (self.friction_hp_out + white - self.friction_hp_in);
        self.friction_hp_in = white;
        self.friction_hp_out = hp;
        let bp = self.friction_lp_out + self.friction_lp_alpha * (hp - self.friction_lp_out);
        self.friction_lp_out = bp;

        let mono =
            (hum * 0.72 + bp.clamp(-1.0, 1.0) * 0.28) * self.friction_env * GAZE_FRICTION_MAX_GAIN;
        let (l, r) = pan_stereo(mono, pan);
        (
            l.clamp(-GAZE_FRICTION_MAX_GAIN, GAZE_FRICTION_MAX_GAIN),
            r.clamp(-GAZE_FRICTION_MAX_GAIN, GAZE_FRICTION_MAX_GAIN),
        )
    }

    fn drain_sfx_triggers(&mut self) {
        while let Some(kind) = self.sfx_consumer.try_pop() {
            let slot = self
                .voices
                .iter()
                .position(|v| !v.active)
                .unwrap_or_else(|| {
                    let idx = self.voice_cursor;
                    self.voice_cursor = (self.voice_cursor + 1) % MAX_SFX_VOICES;
                    idx
                });
            self.rng_seed = self
                .rng_seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            self.voices[slot].trigger(kind, self.sample_rate, self.rng_seed);
        }
    }
}

impl AuxAudioSource for ChamberAudioMixer {
    fn observe_dry_stereo_48k(&mut self, dry: &[f32]) {
        let session_active = self.control.session_active.load(Ordering::Acquire);
        let whisper_on =
            session_active && self.control.whisper_echo_enabled.load(Ordering::Acquire);
        let dual_level = if session_active {
            self.control
                .cognitive_overload_level
                .load(Ordering::Acquire)
        } else {
            0
        };
        let voice_active = self.control.voice_active.load(Ordering::Acquire);
        self.whisper_echo
            .observe_dry_stereo(dry, voice_active, whisper_on);
        self.whisper_echo
            .observe_dry_stereo_dual(dry, voice_active, dual_level);
    }

    fn render_stereo_48k(&mut self, out: &mut [f32]) {
        self.drain_sfx_triggers();

        let hum_gain = f32::from_bits(self.control.hum_gain_bits.load(Ordering::Acquire));
        let sfx_gain = f32::from_bits(self.control.sfx_gain_bits.load(Ordering::Acquire));
        let synth_gain = f32::from_bits(self.control.synth_gain_bits.load(Ordering::Acquire));
        let session_scale = f32::from_bits(self.control.session_scale_bits.load(Ordering::Acquire));
        let hum_enabled = self.control.hum_enabled.load(Ordering::Acquire);
        let session_active = self.control.session_active.load(Ordering::Acquire);
        let ducking_enabled = self.control.ducking_enabled.load(Ordering::Acquire);
        let voice_active = self.control.voice_active.load(Ordering::Acquire);
        let whisper_on =
            session_active && self.control.whisper_echo_enabled.load(Ordering::Acquire);
        let dual_level = if session_active {
            self.control
                .cognitive_overload_level
                .load(Ordering::Acquire)
        } else {
            0
        };
        let noise_mode = NoiseBedMode::from_u8(self.control.noise_mode.load(Ordering::Acquire));
        let binaural =
            BinauralBeatPreset::from_u8(self.control.binaural_preset.load(Ordering::Acquire));
        let friction_raw = f32::from_bits(
            self.control
                .gaze_friction_level_bits
                .load(Ordering::Acquire),
        );
        let friction_target = if session_active && friction_raw.is_finite() {
            (friction_raw.clamp(0.0, 1.0) * session_scale).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let friction_pan_raw =
            f32::from_bits(self.control.gaze_friction_pan_bits.load(Ordering::Acquire));
        let friction_pan = if friction_pan_raw.is_finite() {
            friction_pan_raw.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let friction_harsh =
            session_active && self.control.gaze_harsh_aversion.load(Ordering::Acquire);
        let comfort_duck_raw = f32::from_bits(
            self.control
                .gaze_comfort_duck_gain_bits
                .load(Ordering::Acquire),
        );
        let comfort_duck_target = if session_active && comfort_duck_raw.is_finite() {
            comfort_duck_raw.clamp(0.25, 1.0)
        } else {
            1.0
        };

        // Sidechain `-6 dB` ducking target & precomputed attack/release coefficients.
        let duck_target = if ducking_enabled && voice_active {
            SPEECH_DUCK_GAIN_6DB
        } else {
            1.0
        };
        let duck_attack_alpha = self.duck_attack_alpha;
        let duck_release_alpha = self.duck_release_alpha;
        let env_alpha = self.env_alpha;

        let hum_target = if hum_enabled && session_active {
            hum_gain * session_scale
        } else {
            0.0
        };
        let pink_target = if session_active && noise_mode == NoiseBedMode::Pink {
            synth_gain * session_scale
        } else {
            0.0
        };
        let brown_target = if session_active && noise_mode == NoiseBedMode::Brown {
            synth_gain * session_scale
        } else {
            0.0
        };
        let alpha_target = if session_active && binaural == BinauralBeatPreset::Alpha10Hz {
            synth_gain * session_scale * 0.45
        } else {
            0.0
        };
        let theta_target = if session_active && binaural == BinauralBeatPreset::Theta5_5Hz {
            synth_gain * session_scale * 0.45
        } else {
            0.0
        };

        for frame in out.chunks_exact_mut(INTERNAL_CHANNELS) {
            let duck_alpha = if duck_target < self.duck_gain {
                duck_attack_alpha
            } else {
                duck_release_alpha
            };
            self.duck_gain += (duck_target - self.duck_gain) * duck_alpha;

            self.hum_env += (hum_target - self.hum_env) * env_alpha;
            self.pink_env += (pink_target - self.pink_env) * env_alpha;
            self.brown_env += (brown_target - self.brown_env) * env_alpha;
            self.alpha_env += (alpha_target - self.alpha_env) * env_alpha;
            self.theta_env += (theta_target - self.theta_env) * env_alpha;
            self.comfort_duck_smooth +=
                (comfort_duck_target - self.comfort_duck_smooth) * env_alpha;

            let mut mix_l = 0.0_f32;
            let mut mix_r = 0.0_f32;
            let comfort_mul = self.comfort_duck_smooth;

            // 1. Soft chamber ventilation hum (ducked -6 dB during speech, -12 dB during Painful look-away).
            if self.hum_env > 1e-5 {
                let n_l = self.hum_noise_l.get_mono() * 0.55;
                let n_r = self.hum_noise_r.get_mono() * 0.55;
                let drone = self.hum_drone_a.get_mono() * 0.16 + self.hum_drone_b.get_mono() * 0.06;
                let g = self.hum_env * self.duck_gain * comfort_mul;
                mix_l += (n_l + drone) * g;
                mix_r += (n_r + drone) * g;
            }

            // 2. Optional fundsp Pink / Brown noise bed (softly attenuated ~-3 dB during speech).
            if self.pink_env > 1e-5 {
                let g = self.pink_env * (0.65 + 0.35 * self.duck_gain) * 0.35 * comfort_mul;
                mix_l += self.pink_l.get_mono() * g;
                mix_r += self.pink_r.get_mono() * g;
            }
            if self.brown_env > 1e-5 {
                let g = self.brown_env * (0.65 + 0.35 * self.duck_gain) * 0.55 * comfort_mul;
                mix_l += self.brown_l.get_mono() * g;
                mix_r += self.brown_r.get_mono() * g;
            }

            // 3. Optional fundsp Alpha (10 Hz) / Theta (5.5 Hz) binaural carrier bed.
            if self.alpha_env > 1e-5 {
                mix_l += self.alpha_l.get_mono() * self.alpha_env * comfort_mul;
                mix_r += self.alpha_r.get_mono() * self.alpha_env * comfort_mul;
            }
            if self.theta_env > 1e-5 {
                mix_l += self.theta_l.get_mono() * self.theta_env * comfort_mul;
                mix_r += self.theta_r.get_mono() * self.theta_env * comfort_mul;
            }

            // 4. Polyphonic one-shot mechanical lock-in/release & aftercare chime SFX.
            let mut sfx_l = 0.0_f32;
            let mut sfx_r = 0.0_f32;
            for voice in &mut self.voices {
                if voice.active {
                    let (vl, vr) = voice.tick(self.sample_rate);
                    sfx_l += vl;
                    sfx_r += vr;
                }
            }
            mix_l += sfx_l * sfx_gain;
            mix_r += sfx_r * sfx_gain;

            // 5. Optional whispered voice-tail echo bus & FEAT-36 dual-tap staggered stereo panning.
            let (wl, wr) = self.whisper_echo.tick(whisper_on, session_scale);
            let (dl, dr) = self.whisper_echo.tick_dual(dual_level, session_scale);
            // 6. Opt-in FEAT-45 directional friction (<= -14 dB) or FEAT-52 harsh aversion bus (<= -8 dB).
            let (fl, fr) = self.tick_friction_bus(friction_target, friction_pan, friction_harsh);
            mix_l += (wl + dl) * comfort_mul + fl;
            mix_r += (wr + dr) * comfort_mul + fr;

            frame[0] = mix_l.clamp(-1.0, 1.0);
            frame[1] = mix_r.clamp(-1.0, 1.0);
        }

        self.control
            .live_duck_gain_bits
            .store(self.duck_gain.to_bits(), Ordering::Release);
    }
}

/// Non-Send / thread-safe producer resource allowing Bevy systems to push one-shot chamber SFX
/// and sync live ambience/synth parameters into the CPAL callback.
#[derive(Resource)]
pub struct ChamberAudioRuntime {
    pub control: Arc<ChamberMixerControl>,
    sfx_producer: std::sync::Mutex<HeapProd<ChamberSfxKind>>,
}

impl ChamberAudioRuntime {
    pub fn new(control: Arc<ChamberMixerControl>, sfx_producer: HeapProd<ChamberSfxKind>) -> Self {
        Self {
            control,
            sfx_producer: std::sync::Mutex::new(sfx_producer),
        }
    }

    pub fn trigger_sfx(&self, kind: ChamberSfxKind) {
        if let Ok(mut prod) = self.sfx_producer.lock() {
            let _ = prod.try_push(kind);
        }
    }
}

/// Helper for tests & diagnostics: renders `num_frames` at canonical 48 kHz.
pub fn render_mixer_frames(mixer: &mut ChamberAudioMixer, num_frames: usize) -> Vec<f32> {
    let mut buf = vec![0.0_f32; num_frames * INTERNAL_CHANNELS];
    mixer.render_stereo_48k(&mut buf);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use comply_media::{
        AudioCallbackControl, AudioOutputProcessor, DspAudioTap, INTERNAL_SAMPLE_RATE, MediaClock,
    };
    use ringbuf::traits::Observer;

    fn rms_stereo(samples: &[f32]) -> (f32, f32) {
        let mut sl = 0.0_f64;
        let mut sr = 0.0_f64;
        let frames = samples.len() / 2;
        for f in samples.chunks_exact(2) {
            sl += (f[0] as f64) * (f[0] as f64);
            sr += (f[1] as f64) * (f[1] as f64);
        }
        (
            (sl / frames.max(1) as f64).sqrt() as f32,
            (sr / frames.max(1) as f64).sqrt() as f32,
        )
    }

    fn count_positive_zero_crossings(samples: &[f32], channel: usize) -> usize {
        let mut count = 0usize;
        let mut prev = 0.0_f32;
        for (i, frame) in samples.chunks_exact(2).enumerate() {
            let cur = frame[channel];
            if i > 0 && prev <= 0.0 && cur > 0.0 {
                count += 1;
            }
            prev = cur;
        }
        count
    }

    #[test]
    fn speech_ducking_attenuates_ambient_hum_by_6db_and_swells_during_pauses() {
        let (mut mixer, control, _prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
        let cfg = ChamberAmbienceConfig {
            hum_enabled: true,
            hum_gain: 0.35,
            ducking_enabled: true,
            session_ambience_active: true,
            session_gain_scale: 1.0,
            ..Default::default()
        };

        // 1. Settle hum with voice_active = false.
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 12_000); // 250ms warmup
        let unducked = render_mixer_frames(&mut mixer, 24_000); // 500ms baseline
        let (unducked_rms, _) = rms_stereo(&unducked);
        assert!(
            unducked_rms > 0.01,
            "ambient hum should be audible: {unducked_rms}"
        );

        // 2. Speech starts -> duck_gain ramps down to -6 dB (~0.501).
        control.sync_from_config(&cfg, true);
        let _ = render_mixer_frames(&mut mixer, 12_000); // 250ms attack
        let duck_gain = control.live_duck_gain();
        assert!(
            (duck_gain - SPEECH_DUCK_GAIN_6DB).abs() < 0.02,
            "expected -6 dB duck gain (~0.501), got {duck_gain}"
        );
        let ducked = render_mixer_frames(&mut mixer, 24_000);
        let (ducked_rms, _) = rms_stereo(&ducked);
        let ratio = ducked_rms / unducked_rms;
        assert!(
            (0.42..=0.58).contains(&ratio),
            "ambient hum RMS should drop ~-6 dB (ratio ~0.50), got {ratio:.3}"
        );

        // 3. Speech pauses -> hum gently swells back toward 1.0.
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 96_000); // 2.0s release
        assert!(
            control.live_duck_gain() > 0.96,
            "ambient hum should swell back during pauses, got {}",
            control.live_duck_gain()
        );
    }

    #[test]
    fn entrainment_synth_generates_pink_brown_and_accurate_alpha_theta_binaural_carriers() {
        let (mut mixer, control, _prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);

        // 1. Pink noise bed active.
        let mut cfg = ChamberAmbienceConfig {
            hum_enabled: false,
            noise_mode: NoiseBedMode::Pink,
            binaural_preset: BinauralBeatPreset::Off,
            synth_gain: 0.40,
            session_ambience_active: true,
            ..Default::default()
        };
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 8_000);
        let pink_buf = render_mixer_frames(&mut mixer, 24_000);
        let (pl, pr) = rms_stereo(&pink_buf);
        assert!(
            pl > 0.01 && pr > 0.01,
            "pink noise must render stereo audio: ({pl}, {pr})"
        );

        // 2. Switch to Alpha 10 Hz binaural (200 Hz L / 210 Hz R) without noise.
        cfg.noise_mode = NoiseBedMode::Off;
        cfg.binaural_preset = BinauralBeatPreset::Alpha10Hz;
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 12_000); // let pink decay & alpha rise
        let alpha_1s = render_mixer_frames(&mut mixer, INTERNAL_SAMPLE_RATE as usize);
        let freq_l = count_positive_zero_crossings(&alpha_1s, 0);
        let freq_r = count_positive_zero_crossings(&alpha_1s, 1);
        assert!(
            (198..=202).contains(&freq_l) && (208..=212).contains(&freq_r),
            "Alpha 10 Hz carrier should be ~200 Hz L / ~210 Hz R, got ({freq_l}, {freq_r})"
        );

        // 3. Switch to Theta 5.5 Hz binaural (180 Hz L / 185.5 Hz R) over 2 seconds.
        cfg.binaural_preset = BinauralBeatPreset::Theta5_5Hz;
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 12_000);
        let theta_2s = render_mixer_frames(&mut mixer, INTERNAL_SAMPLE_RATE as usize * 2);
        let cycles_l = count_positive_zero_crossings(&theta_2s, 0); // ~360 cycles in 2s
        let cycles_r = count_positive_zero_crossings(&theta_2s, 1); // ~371 cycles in 2s
        let beat_diff_2s = cycles_r as i32 - cycles_l as i32; // ~11 cycles in 2s = 5.5 Hz!
        assert!(
            (10..=12).contains(&beat_diff_2s),
            "Theta 5.5 Hz carrier beat over 2s should be ~11 cycles, got L={cycles_l}, R={cycles_r}"
        );

        // 4. Disable cleanly -> decays to silence.
        cfg.binaural_preset = BinauralBeatPreset::Off;
        control.sync_from_config(&cfg, false);
        let _ = render_mixer_frames(&mut mixer, 24_000);
        let quiet = render_mixer_frames(&mut mixer, 4_800);
        let (ql, qr) = rms_stereo(&quiet);
        assert!(
            ql < 1e-4 && qr < 1e-4,
            "disabled synth must decay to silence: ({ql}, {qr})"
        );
    }

    #[test]
    fn mechanical_lock_in_release_and_aftercare_chime_sfx_render_with_spatial_pan() {
        let (mut mixer, control, mut sfx_prod) =
            ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
        let cfg = ChamberAmbienceConfig {
            hum_enabled: false,
            sfx_gain: 0.60,
            session_ambience_active: false,
            ..Default::default()
        };
        control.sync_from_config(&cfg, false);

        // Left-panned HydraulicLatch -> Left RMS clearly exceeds Right RMS.
        assert!(
            sfx_prod
                .try_push(ChamberSfxKind::HydraulicLatch { pan: -0.75 })
                .is_ok()
        );
        let latch_buf = render_mixer_frames(&mut mixer, 12_000);
        let (ll, lr) = rms_stereo(&latch_buf);
        assert!(
            ll > lr * 2.0 && ll > 0.02,
            "left latch should pan left: L={ll}, R={lr}"
        );

        // Right-panned HydraulicRelease -> Right RMS clearly exceeds Left RMS.
        assert!(
            sfx_prod
                .try_push(ChamberSfxKind::HydraulicRelease { pan: 0.75 })
                .is_ok()
        );
        let rel_buf = render_mixer_frames(&mut mixer, 14_000);
        let (rl, rr) = rms_stereo(&rel_buf);
        assert!(
            rr > rl * 2.0 && rr > 0.02,
            "right release should pan right: L={rl}, R={rr}"
        );

        // AftercareChime plays clearly even when session ambience is inactive.
        assert!(sfx_prod.try_push(ChamberSfxKind::AftercareChime).is_ok());
        let chime_buf = render_mixer_frames(&mut mixer, 48_000);
        let (cl, cr) = rms_stereo(&chime_buf);
        assert!(
            cl > 0.02 && cr > 0.02,
            "aftercare chime must be audible: L={cl}, R={cr}"
        );
    }

    #[test]
    fn aux_bus_mixes_into_cpal_output_without_polluting_dsp_tap_and_obeys_emergency_fade() {
        let (mut pcm_prod, pcm_cons) = HeapRb::<f32>::new(48_000 * 2).split();
        let (tap_prod, dsp_tap) = DspAudioTap::create_pair();
        let tap_cons = dsp_tap.take_consumer().unwrap();
        let clock = MediaClock::default();
        clock.set_volume_cap(0.8);
        clock.set_user_gain(0.8);
        let cb_control = Arc::new(AudioCallbackControl::new());

        let (mixer, mixer_control, _sfx_prod) =
            ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
        mixer_control.sync_from_config(
            &ChamberAmbienceConfig {
                hum_enabled: true,
                hum_gain: 0.30,
                noise_mode: NoiseBedMode::Brown,
                synth_gain: 0.30,
                session_ambience_active: true,
                ..Default::default()
            },
            false,
        );
        cb_control.install_aux_source(Box::new(mixer));

        let mut processor =
            AudioOutputProcessor::new(pcm_cons, tap_prod, clock.clone(), Arc::clone(&cb_control));

        // Feed silent primary media while aux hum + brown noise are active.
        for _ in 0..24_000 {
            let _ = pcm_prod.try_push(0.0);
        }
        cb_control.request_play(10);

        let mut out = vec![0.0_f32; 12_000 * 2];
        processor.render_stereo_48k(&mut out);

        // Output contains audible aux bus, yet DspAudioTap saw ONLY silent primary media (no VAD feedback!).
        let (out_rms, _) = rms_stereo(&out);
        assert!(out_rms > 0.01, "CPAL output must mix aux bus: {out_rms}");

        let mut tap_samples = Vec::new();
        let mut tap_c = tap_cons;
        while tap_c.occupied_len() > 0 {
            if let Some(s) = tap_c.try_pop() {
                tap_samples.push(s);
            }
        }
        let tap_peak = tap_samples
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        assert!(
            tap_peak < 1e-6,
            "DspAudioTap must contain ONLY primary media (no aux feedback), got peak {tap_peak}"
        );

        // Trigger 150ms emergency safeword fade -> aux bus + media ramp cleanly to exact 0.0!
        cb_control.request_emergency_fade(150);
        let mut fade_out = vec![0.0_f32; 9_600 * 2]; // 200ms > 150ms fade
        processor.render_stereo_48k(&mut fade_out);
        let tail = &fade_out[fade_out.len() - 400..];
        let tail_peak = tail.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert_eq!(
            tail_peak, 0.0,
            "Emergency safeword must fade aux bus cleanly to 0.0"
        );
    }

    #[test]
    fn whisper_echo_triggers_on_voice_falling_edge_caps_minus_18db_and_silences_within_150ms() {
        let sr = INTERNAL_SAMPLE_RATE;
        let mut echo = WhisperEchoProcessor::new(sr);

        // 1. Feed 1.0s of 900 Hz spoken-band tone while voice_active == true -> must NOT play yet.
        let mut speech_buf = vec![0.0_f32; sr as usize * INTERNAL_CHANNELS];
        for i in 0..(sr as usize) {
            let s = (TAU * 900.0 * (i as f32) / (sr as f32)).sin() * 0.85;
            speech_buf[i * 2] = s;
            speech_buf[i * 2 + 1] = s;
        }
        echo.observe_dry_stereo(&speech_buf, true, true);
        assert!(
            !echo.is_playing(),
            "echo must wait for voice_active falling edge"
        );

        // 2. voice_active transitions true -> false -> whispered tail playback starts!
        let silence = [0.0_f32; 512];
        echo.observe_dry_stereo(&silence, false, true);
        assert!(
            echo.is_playing(),
            "echo should trigger after >= 0.8s phrase ends"
        );

        let mut peak = 0.0_f32;
        for _ in 0..(sr as usize / 2) {
            let (l, r) = echo.tick(true, 1.0);
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(
            peak > 0.005,
            "whispered echo should be softly audible; peak={peak}"
        );
        assert!(
            peak <= WHISPER_ECHO_MAX_GAIN + 1e-5,
            "whispered echo peak ({peak}) exceeded -18 dB ceiling ({WHISPER_ECHO_MAX_GAIN})"
        );

        // 3. Disable immediately (simulating Pause / SleepFade / Emergency) -> silences well within 150ms.
        let mut end_peak = 0.0_f32;
        let frames_150ms = (sr as f32 * 0.150) as usize;
        for i in 0..frames_150ms {
            let (l, r) = echo.tick(false, 1.0);
            if i + 256 >= frames_150ms {
                end_peak = end_peak.max(l.abs()).max(r.abs());
            }
        }
        assert!(
            end_peak < 0.002,
            "whisper echo must ramp cleanly to silence within 150ms; end_peak={end_peak}"
        );
    }

    #[test]
    fn dual_tap_cognitive_overload_staggers_320ms_l_680ms_r_caps_minus_16db_and_silences_within_150ms()
     {
        let sr = INTERNAL_SAMPLE_RATE;
        let mut echo = WhisperEchoProcessor::new(sr);
        let block_frames = 480_usize; // 10ms blocks
        let mut dry = vec![0.0_f32; block_frames * INTERNAL_CHANNELS];

        // 1. Feed a 120ms burst of 1.2 kHz vocal-band tone followed by 900ms of silence
        // in Intense mode (level 2, ceiling <= -16 dB).
        let mut early_l_energy = 0.0_f32;
        let mut early_r_energy = 0.0_f32;
        let mut late_l_energy = 0.0_f32;
        let mut late_r_energy = 0.0_f32;
        let mut max_peak_intense = 0.0_f32;

        for block_idx in 0..100 {
            let t_ms = block_idx * 10;
            let voice_on = t_ms < 120;
            for i in 0..block_frames {
                let sample_idx = block_idx * block_frames + i;
                let s = if voice_on {
                    (TAU * 1_200.0 * (sample_idx as f32) / (sr as f32)).sin() * 0.90
                } else {
                    0.0
                };
                dry[i * 2] = s;
                dry[i * 2 + 1] = s;
            }
            echo.observe_dry_stereo_dual(&dry, voice_on, 2);
            for _ in 0..block_frames {
                let (l, r) = echo.tick_dual(2, 1.0);
                max_peak_intense = max_peak_intense.max(l.abs()).max(r.abs());
                // Window around Left tap (320ms..440ms): Left channel must clearly dominate Right.
                if (330..440).contains(&t_ms) {
                    early_l_energy += l * l;
                    early_r_energy += r * r;
                }
                // Window around Right tap (680ms..800ms): Right channel must clearly dominate Left.
                if (690..800).contains(&t_ms) {
                    late_l_energy += l * l;
                    late_r_energy += r * r;
                }
            }
        }

        assert!(
            early_l_energy > early_r_energy * 2.5 && early_l_energy > 0.05,
            "320ms Left tap must dominate early window: L={early_l_energy}, R={early_r_energy}"
        );
        assert!(
            late_r_energy > late_l_energy * 2.5 && late_r_energy > 0.05,
            "680ms Right tap must dominate late window: L={late_l_energy}, R={late_r_energy}"
        );
        assert!(
            max_peak_intense <= WHISPER_ECHO_DUAL_TAP_INTENSE_MAX_GAIN + 1e-5,
            "Intense dual-tap peak ({max_peak_intense}) exceeded -16 dB ceiling"
        );

        // 2. Verify Subtle mode (level 1) strictly caps at <= -18 dB.
        let mut max_peak_subtle = 0.0_f32;
        for block_idx in 0..50 {
            for i in 0..block_frames {
                let sample_idx = block_idx * block_frames + i;
                let s = (TAU * 1_200.0 * (sample_idx as f32) / (sr as f32)).sin() * 0.95;
                dry[i * 2] = s;
                dry[i * 2 + 1] = s;
            }
            echo.observe_dry_stereo_dual(&dry, true, 1);
            for _ in 0..block_frames {
                let (l, r) = echo.tick_dual(1, 1.0);
                max_peak_subtle = max_peak_subtle.max(l.abs()).max(r.abs());
            }
        }
        assert!(
            max_peak_subtle <= WHISPER_ECHO_MAX_GAIN + 1e-5,
            "Subtle dual-tap peak ({max_peak_subtle}) exceeded -18 dB ceiling"
        );

        // 3. Emergency / SleepFade cutoff silences cleanly within <= 150 ms.
        let silence = vec![0.0_f32; block_frames * INTERNAL_CHANNELS];
        let mut tail_peak = 0.0_f32;
        for block_idx in 0..15 {
            echo.observe_dry_stereo_dual(&silence, false, 0);
            for _ in 0..block_frames {
                let (l, r) = echo.tick_dual(0, 1.0);
                if block_idx == 14 {
                    tail_peak = tail_peak.max(l.abs()).max(r.abs());
                }
            }
        }
        assert!(
            tail_peak < 0.001,
            "Dual-tap cognitive overload must fade cleanly to silence within 150ms; tail_peak={tail_peak}"
        );
    }

    #[test]
    fn gaze_friction_bus_respects_minus_14db_cap_stereo_pan_and_150ms_cutoff() {
        let (mut mixer, control, _sfx_prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);

        // Turn hum off so we isolate the FEAT-45 directional friction bus cleanly.
        let mut cfg = ChamberAmbienceConfig {
            hum_enabled: false,
            session_ambience_active: true,
            session_gain_scale: 1.0,
            gaze_friction_level: 1.0,
            gaze_friction_pan: 1.0,
            ..Default::default()
        };
        control.sync_from_config(&cfg, false);

        // Render 250ms (12,000 frames) panned full Right (+1.0).
        let buf_r = render_mixer_frames(&mut mixer, 12_000);
        let mut peak_r = 0.0_f32;
        let mut l_energy = 0.0_f32;
        let mut r_energy = 0.0_f32;
        for f in buf_r.chunks_exact(INTERNAL_CHANNELS) {
            peak_r = peak_r.max(f[0].abs()).max(f[1].abs());
            l_energy += f[0] * f[0];
            r_energy += f[1] * f[1];
        }
        assert!(
            peak_r > 0.02 && peak_r <= GAZE_FRICTION_MAX_GAIN + 1e-5,
            "friction bus must remain audible yet strictly <= -14 dB ({GAZE_FRICTION_MAX_GAIN}); peak={peak_r}"
        );
        assert!(
            r_energy > l_energy * 2.5,
            "pan=+1.0 should favor right ear strongly: L={l_energy}, R={r_energy}"
        );

        // Pan full Left (-1.0).
        cfg.gaze_friction_pan = -1.0;
        control.sync_from_config(&cfg, false);
        let buf_l = render_mixer_frames(&mut mixer, 12_000);
        let mut l2 = 0.0_f32;
        let mut r2 = 0.0_f32;
        for f in buf_l.chunks_exact(INTERNAL_CHANNELS) {
            l2 += f[0] * f[0];
            r2 += f[1] * f[1];
        }
        assert!(
            l2 > r2 * 2.5,
            "pan=-1.0 should favor left ear strongly: L={l2}, R={r2}"
        );

        // Zero gaze_friction_level -> must decay to silence within <= 150ms (7200 frames).
        cfg.gaze_friction_level = 0.0;
        control.sync_from_config(&cfg, false);
        let fade_buf = render_mixer_frames(&mut mixer, 7_200);
        let tail_start = (7_200 - 256) * INTERNAL_CHANNELS;
        let tail_peak = fade_buf[tail_start..]
            .iter()
            .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            tail_peak < 1e-3,
            "friction bus must fade cleanly to silence within <= 150ms; tail_peak={tail_peak}"
        );
    }

    #[test]
    fn painful_harsh_aversion_bus_respects_minus_8db_cap_ducks_hum_and_fades_within_150ms() {
        let (mut mixer, control, _sfx_prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);

        // Baseline soothing chamber hum at full comfort gain.
        let mut cfg = ChamberAmbienceConfig {
            hum_enabled: true,
            hum_gain: 0.35,
            session_ambience_active: true,
            session_gain_scale: 1.0,
            gaze_friction_level: 0.0,
            gaze_friction_pan: 0.0,
            gaze_harsh_aversion: false,
            gaze_comfort_duck_gain: 1.0,
            ..Default::default()
        };
        control.sync_from_config(&cfg, false);
        let warm_buf = render_mixer_frames(&mut mixer, 12_000);
        let warm_rms = (warm_buf[12_000..].iter().map(|v| v * v).sum::<f32>()
            / (warm_buf.len() - 12_000) as f32)
            .sqrt();

        // Engage comfort duck (-12 dB) alone first -> soothing hum drops substantially.
        cfg.gaze_comfort_duck_gain = 0.251_188_64;
        control.sync_from_config(&cfg, false);
        let ducked_buf = render_mixer_frames(&mut mixer, 12_000);
        let ducked_rms = (ducked_buf[12_000..].iter().map(|v| v * v).sum::<f32>()
            / (ducked_buf.len() - 12_000) as f32)
            .sqrt();
        assert!(
            ducked_rms < warm_rms * 0.45,
            "Painful comfort ducking must attenuate hum strongly: warm={warm_rms}, ducked={ducked_rms}"
        );

        // Engage Painful harsh psychoacoustic aversion panned full Right (+1.0) with hum muted to inspect ceiling.
        cfg.hum_enabled = false;
        cfg.gaze_friction_level = 1.0;
        cfg.gaze_friction_pan = 1.0;
        cfg.gaze_harsh_aversion = true;
        control.sync_from_config(&cfg, false);
        let harsh_buf = render_mixer_frames(&mut mixer, 12_000);
        let mut peak = 0.0_f32;
        let mut l_e = 0.0_f32;
        let mut r_e = 0.0_f32;
        for f in harsh_buf.chunks_exact(INTERNAL_CHANNELS) {
            peak = peak.max(f[0].abs()).max(f[1].abs());
            l_e += f[0] * f[0];
            r_e += f[1] * f[1];
        }
        assert!(
            peak > GAZE_FRICTION_MAX_GAIN && peak <= GAZE_PAINFUL_MAX_GAIN + 1e-5,
            "Harsh aversion bus must exceed Mild/Strict (-14 dB) yet strictly obey <= -8 dB ({GAZE_PAINFUL_MAX_GAIN}); peak={peak}"
        );
        assert!(
            r_e > l_e * 4.0,
            "Harsh aversion must aggressively pan toward straying ear: L={l_e}, R={r_e}"
        );

        // Emergency zero -> silence within <= 150ms (7,200 frames).
        cfg.gaze_friction_level = 0.0;
        cfg.gaze_harsh_aversion = false;
        cfg.gaze_comfort_duck_gain = 1.0;
        control.sync_from_config(&cfg, false);
        let tail_buf = render_mixer_frames(&mut mixer, 7_200);
        let tail_start = (7_200 - 256) * INTERNAL_CHANNELS;
        let tail_peak = tail_buf[tail_start..]
            .iter()
            .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            tail_peak < 1e-3,
            "Painful harsh aversion must silence within <= 150ms; tail_peak={tail_peak}"
        );
    }

    #[test]
    fn aux_chamber_mixer_continues_rendering_while_primary_processor_is_idle_and_obeys_emergency_fade()
     {
        let pcm_rb = HeapRb::<f32>::new(48_000);
        let (_pcm_prod, pcm_cons) = pcm_rb.split();
        let (tap_prod, _dsp_tap) = DspAudioTap::create_pair();
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        clock.set_volume_cap(0.80);
        let audio_ctrl = Arc::new(AudioCallbackControl::new());

        let (mixer, mixer_ctrl, _sfx_prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
        audio_ctrl.install_aux_source(Box::new(mixer));

        mixer_ctrl.sync_from_config(
            &ChamberAmbienceConfig {
                hum_enabled: true,
                hum_gain: 0.25,
                noise_mode: NoiseBedMode::Pink,
                binaural_preset: BinauralBeatPreset::Theta5_5Hz,
                synth_gain: 0.40,
                session_ambience_active: true,
                session_gain_scale: 1.0,
                ..Default::default()
            },
            false,
        );

        let mut processor =
            AudioOutputProcessor::new(pcm_cons, tap_prod, clock.clone(), audio_ctrl.clone());
        // Media stays completely unloaded (`PlaybackState::Stopped` / ProcessorPhase::Idle).
        let mut buf = vec![0.0_f32; 9600 * INTERNAL_CHANNELS];
        processor.render_stereo_48k(&mut buf);

        let peak = buf.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            peak > 0.02 && peak <= 0.80 + 1e-4,
            "Aux synth/hum must stay audible while primary media is unloaded: peak={peak}"
        );
        assert_eq!(clock.state(), comply_media::PlaybackState::Stopped);

        // Emergency eject must still ramp aux output cleanly to silence within 150ms (7200 frames).
        audio_ctrl.request_emergency_fade(150);
        let mut fade = vec![0.0_f32; 7200 * INTERNAL_CHANNELS];
        processor.render_stereo_48k(&mut fade);
        let tail_peak = fade[(7200 - 4) * INTERNAL_CHANNELS..]
            .iter()
            .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            tail_peak < 1e-3,
            "Aux synth must still silence within 150ms on emergency fade: tail_peak={tail_peak}"
        );
    }

    #[test]
    fn reception_step_chime_and_door_unlock_render_cleanly_within_minus_16db_cap() {
        let (mut mixer, control, mut sfx_prod) =
            ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
        control.sync_from_config(
            &ChamberAmbienceConfig {
                session_ambience_active: false,
                sfx_gain: 0.80,
                ..Default::default()
            },
            false,
        );

        let minus_16db_linear = 0.158_5_f32;
        for kind in [
            ChamberSfxKind::ReceptionStepChime,
            ChamberSfxKind::ReceptionDoorUnlock,
        ] {
            assert!(sfx_prod.try_push(kind).is_ok());
            let active = render_mixer_frames(&mut mixer, 40_000);
            let peak = active.iter().fold(0.0_f32, |acc, &s| {
                assert!(s.is_finite(), "Reception SFX sample must be finite");
                acc.max(s.abs())
            });
            assert!(
                peak > 0.005 && peak <= minus_16db_linear,
                "{kind:?} peak={peak} exceeded <= -16 dB ({minus_16db_linear}) or was silent"
            );

            let tail = render_mixer_frames(&mut mixer, 1_024);
            let tail_peak = tail.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
            assert_eq!(tail_peak, 0.0, "{kind:?} must settle cleanly to exact 0.0");
        }
    }
}
