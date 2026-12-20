use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(not(target_arch = "wasm32"))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(not(target_arch = "wasm32"))]
use cpal::{SampleFormat, Stream, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer};
use ringbuf::{HeapCons, HeapProd};
#[cfg(not(target_arch = "wasm32"))]
use tracing::{info, warn};

#[cfg(not(target_arch = "wasm32"))]
use crate::clock::INTERNAL_SAMPLE_RATE;
use crate::clock::{INTERNAL_CHANNELS, MediaClock, PlaybackState};
#[cfg(not(target_arch = "wasm32"))]
use crate::resampler::StereoResampler;

/// Default pop-free fade-in duration (ms) when starting or resuming playback.
pub const PLAY_FADE_IN_MS: u32 = 25;

/// Default smooth fade-out duration (ms) on pause, stop, or emergency safeword eject.
pub const STOP_FADE_OUT_MS: u32 = 150;

/// Desired transport state communicated lock-free from Bevy systems to the audio callback.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[repr(u8)]
pub enum AudioTargetMode {
    Stopped = 0,
    Playing = 1,
    Paused = 2,
    EmergencyStopped = 3,
}

impl AudioTargetMode {
    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Playing,
            2 => Self::Paused,
            3 => Self::EmergencyStopped,
            _ => Self::Stopped,
        }
    }
}

/// Secondary real-time stereo 48 kHz audio source mixed into the CPAL output callback
/// (after `DspAudioTap` mirroring and before master safety volume cap & 150ms safeword fade).
pub trait AuxAudioSource: Send + 'static {
    /// Optionally observes the rendered primary stereo 48 kHz dry audio chunk immediately before
    /// [`Self::render_stereo_48k`] (after `DspAudioTap` mirroring, never feeding back into VAD).
    /// Must never allocate or block on locks.
    fn observe_dry_stereo_48k(&mut self, _dry: &[f32]) {}

    /// Fills interleaved 48 kHz stereo `f32` samples into `out` (guaranteed even length).
    /// Must never allocate or block on locks.
    fn render_stereo_48k(&mut self, out: &mut [f32]);
}

/// Lock-free atomic transport and fade control shared between main thread and CPAL audio callback.
pub struct AudioCallbackControl {
    desired_mode: AtomicU8,
    fade_ms: AtomicU32,
    command_seq: AtomicU64,
    has_pending_consumer: AtomicBool,
    pending_consumer: Mutex<Option<HeapCons<f32>>>,
    has_pending_aux: AtomicBool,
    pending_aux: Mutex<Option<Box<dyn AuxAudioSource>>>,
    aux_emergency_muted: AtomicBool,
    aux_fade_ms: AtomicU32,
    muffle_cutoff_hz_bits: AtomicU32,
    comfort_duck_gain_bits: AtomicU32,
}

impl Default for AudioCallbackControl {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioCallbackControl {
    pub fn new() -> Self {
        Self {
            desired_mode: AtomicU8::new(AudioTargetMode::Stopped as u8),
            fade_ms: AtomicU32::new(STOP_FADE_OUT_MS),
            command_seq: AtomicU64::new(0),
            has_pending_consumer: AtomicBool::new(false),
            pending_consumer: Mutex::new(None),
            has_pending_aux: AtomicBool::new(false),
            pending_aux: Mutex::new(None),
            aux_emergency_muted: AtomicBool::new(false),
            aux_fade_ms: AtomicU32::new(STOP_FADE_OUT_MS),
            muffle_cutoff_hz_bits: AtomicU32::new(18_000.0_f32.to_bits()),
            comfort_duck_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
        }
    }

    pub fn request_play(&self, fade_ms: u32) {
        self.desired_mode
            .store(AudioTargetMode::Playing as u8, Ordering::Release);
        self.fade_ms.store(fade_ms, Ordering::Release);
        self.command_seq.fetch_add(1, Ordering::AcqRel);
    }

    /// Atomically transitions to `Playing` ONLY if the current mode is neither `Paused` nor
    /// `EmergencyStopped`, preventing background decoder threads from racing past a safeword eject.
    pub fn request_play_if_not_paused_or_emergency(&self, fade_ms: u32) -> bool {
        let mut cur = self.desired_mode.load(Ordering::Acquire);
        loop {
            if cur == AudioTargetMode::Paused as u8
                || cur == AudioTargetMode::EmergencyStopped as u8
            {
                return false;
            }
            match self.desired_mode.compare_exchange_weak(
                cur,
                AudioTargetMode::Playing as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.fade_ms.store(fade_ms, Ordering::Release);
                    self.command_seq.fetch_add(1, Ordering::AcqRel);
                    return true;
                }
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn request_pause(&self, fade_ms: u32) {
        self.desired_mode
            .store(AudioTargetMode::Paused as u8, Ordering::Release);
        self.fade_ms.store(fade_ms, Ordering::Release);
        self.command_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub fn request_stop(&self, fade_ms: u32) {
        self.desired_mode
            .store(AudioTargetMode::Stopped as u8, Ordering::Release);
        self.fade_ms.store(fade_ms, Ordering::Release);
        self.command_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub fn request_emergency_fade(&self, fade_ms: u32) {
        self.aux_fade_ms.store(fade_ms, Ordering::Release);
        self.aux_emergency_muted.store(true, Ordering::Release);
        self.muffle_cutoff_hz_bits
            .store(18_000.0_f32.to_bits(), Ordering::Release);
        self.comfort_duck_gain_bits
            .store(1.0_f32.to_bits(), Ordering::Release);
        self.desired_mode
            .store(AudioTargetMode::EmergencyStopped as u8, Ordering::Release);
        self.fade_ms.store(fade_ms, Ordering::Release);
        self.command_seq.fetch_add(1, Ordering::AcqRel);
    }

    /// Sets the lock-free low-pass voice muffle cutoff (`260.0..=18_000.0` Hz; `FEAT-45`/`FEAT-52`).
    pub fn set_muffle_cutoff_hz(&self, hz: f32) {
        let clean = if hz.is_finite() {
            hz.clamp(260.0, 18_000.0)
        } else {
            18_000.0
        };
        self.muffle_cutoff_hz_bits
            .store(clean.to_bits(), Ordering::Release);
    }

    pub fn muffle_cutoff_hz(&self) -> f32 {
        let hz = f32::from_bits(self.muffle_cutoff_hz_bits.load(Ordering::Acquire));
        if hz.is_finite() {
            hz.clamp(260.0, 18_000.0)
        } else {
            18_000.0
        }
    }

    /// Sets the lock-free comfort-starvation ducking multiplier (`0.25..=1.0`, `-12 dB` floor; `FEAT-52`).
    pub fn set_comfort_duck_gain(&self, gain: f32) {
        let clean = if gain.is_finite() {
            gain.clamp(0.25, 1.0)
        } else {
            1.0
        };
        self.comfort_duck_gain_bits
            .store(clean.to_bits(), Ordering::Release);
    }

    pub fn comfort_duck_gain(&self) -> f32 {
        let gain = f32::from_bits(self.comfort_duck_gain_bits.load(Ordering::Acquire));
        if gain.is_finite() {
            gain.clamp(0.25, 1.0)
        } else {
            1.0
        }
    }

    pub fn is_play_requested(&self) -> bool {
        self.desired_mode.load(Ordering::Acquire) == AudioTargetMode::Playing as u8
    }

    pub fn is_paused_or_emergency(&self) -> bool {
        let mode = self.desired_mode.load(Ordering::Acquire);
        mode == AudioTargetMode::Paused as u8 || mode == AudioTargetMode::EmergencyStopped as u8
    }

    pub fn set_aux_emergency_muted(&self, muted: bool) {
        self.aux_emergency_muted.store(muted, Ordering::Release);
    }

    /// Atomically installs a real-time secondary [`AuxAudioSource`] (chamber SFX, speech-ducked
    /// ambient hum, and optional `fundsp` entrainment synth bed) into the CPAL callback.
    pub fn install_aux_source(&self, source: Box<dyn AuxAudioSource>) {
        if let Ok(mut guard) = self.pending_aux.lock() {
            *guard = Some(source);
            self.has_pending_aux.store(true, Ordering::Release);
        }
    }

    /// Atomically installs a fresh PCM ring-buffer consumer on Load/Seek so stale frames
    /// from the prior stream/position are dropped without ever racing against newly decoded audio.
    pub fn swap_pcm_consumer(&self, new_consumer: HeapCons<f32>) {
        if let Ok(mut guard) = self.pending_consumer.lock() {
            *guard = Some(new_consumer);
            self.has_pending_consumer.store(true, Ordering::Release);
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ProcessorPhase {
    Idle,
    Playing,
    FadingToPause,
    FadingToStop,
    FadingToEmergencyStop,
}

/// Real-time, lock-free stereo PCM renderer executed inside the CPAL audio callback
/// (and directly invocable in deterministic unit tests without audio hardware).
pub struct AudioOutputProcessor {
    pcm_consumer: HeapCons<f32>,
    dsp_tap_producer: HeapProd<f32>,
    clock: MediaClock,
    control: Arc<AudioCallbackControl>,
    aux_source: Option<Box<dyn AuxAudioSource>>,
    aux_gain: f32,
    phase: ProcessorPhase,
    current_gain: f32,
    ramp_step_per_frame: f32,
    last_command_seq: u64,
    muffle_cutoff_smooth: f32,
    muffle_lp_l: f32,
    muffle_lp_r: f32,
    comfort_duck_smooth: f32,
}

impl AudioOutputProcessor {
    pub fn new(
        pcm_consumer: HeapCons<f32>,
        dsp_tap_producer: HeapProd<f32>,
        clock: MediaClock,
        control: Arc<AudioCallbackControl>,
    ) -> Self {
        Self {
            pcm_consumer,
            dsp_tap_producer,
            clock,
            control,
            aux_source: None,
            aux_gain: 0.0,
            phase: ProcessorPhase::Idle,
            current_gain: 0.0,
            ramp_step_per_frame: 0.0,
            last_command_seq: 0,
            muffle_cutoff_smooth: 18_000.0,
            muffle_lp_l: 0.0,
            muffle_lp_r: 0.0,
            comfort_duck_smooth: 1.0,
        }
    }

    /// Mirrors external stereo PCM frames (e.g. Web Audio `AnalyserNode` tap from `HtmlVideoElement`)
    /// directly into the lock-free `dsp_tap` ring buffer for real-time shaders and `-6 dB` speech ducking.
    pub fn push_external_dsp_tap_samples(&mut self, interleaved_stereo: &[f32]) {
        let even_len = interleaved_stereo.len() & !1;
        if even_len == 0 {
            return;
        }
        let avail = self.dsp_tap_producer.vacant_len() & !1;
        let to_push = even_len.min(avail);
        if to_push > 0 {
            let _ = self
                .dsp_tap_producer
                .push_slice(&interleaved_stereo[..to_push]);
        }
    }

    /// Renders interleaved 48 kHz stereo `f32` frames into `out`, advancing `MediaClock`
    /// and mirroring output frames to the lock-free `dsp_tap` ring buffer.
    pub fn render_stereo_48k(&mut self, out: &mut [f32]) {
        self.poll_control_commands();

        let sample_rate = self.clock.sample_rate() as f32;
        let max_steady_slew = 1.0 / (0.020 * sample_rate).max(1.0); // ~20ms click-free volume slew
        let target_gain = self.clock.effective_target_gain();
        let target_muffle_hz = self.control.muffle_cutoff_hz();
        let target_comfort_duck = self.control.comfort_duck_gain();
        let muffle_slew_alpha = 1.0 - (-1.0 / (0.025 * sample_rate).max(1.0)).exp();
        let mut rendered_frames: u64 = 0;

        for frame in out.chunks_exact_mut(INTERNAL_CHANNELS) {
            match self.phase {
                ProcessorPhase::Idle => {
                    frame[0] = 0.0;
                    frame[1] = 0.0;
                }
                ProcessorPhase::Playing => {
                    if self.pcm_consumer.occupied_len() >= INTERNAL_CHANNELS {
                        let l = self.pcm_consumer.try_pop().unwrap_or(0.0);
                        let r = self.pcm_consumer.try_pop().unwrap_or(0.0);

                        let step = if self.ramp_step_per_frame > 0.0 {
                            self.ramp_step_per_frame
                        } else {
                            max_steady_slew
                        };
                        self.current_gain = move_toward(self.current_gain, target_gain, step);
                        if (self.current_gain - target_gain).abs() < 1e-6 {
                            self.ramp_step_per_frame = 0.0;
                        }

                        // Pure stereo/binaural dry render before optional look-away low-pass muffle & comfort duck.
                        let raw_l = l * self.current_gain;
                        let raw_r = r * self.current_gain;
                        self.muffle_cutoff_smooth +=
                            (target_muffle_hz - self.muffle_cutoff_smooth) * muffle_slew_alpha;
                        self.comfort_duck_smooth +=
                            (target_comfort_duck - self.comfort_duck_smooth) * muffle_slew_alpha;
                        let (out_l, out_r) = if self.muffle_cutoff_smooth >= 17_500.0 {
                            self.muffle_lp_l = raw_l;
                            self.muffle_lp_r = raw_r;
                            (
                                raw_l * self.comfort_duck_smooth,
                                raw_r * self.comfort_duck_smooth,
                            )
                        } else {
                            let lp_alpha = (1.0
                                - (-std::f32::consts::TAU * self.muffle_cutoff_smooth
                                    / sample_rate)
                                    .exp())
                            .clamp(0.001, 1.0);
                            self.muffle_lp_l += (raw_l - self.muffle_lp_l) * lp_alpha;
                            self.muffle_lp_r += (raw_r - self.muffle_lp_r) * lp_alpha;
                            let muffle_t = ((18_000.0 - self.muffle_cutoff_smooth)
                                / (18_000.0 - 260.0))
                                .clamp(0.0, 1.0);
                            let clarity_mul = (1.0 - 0.25 * muffle_t) * self.comfort_duck_smooth;
                            (
                                self.muffle_lp_l * clarity_mul,
                                self.muffle_lp_r * clarity_mul,
                            )
                        };
                        frame[0] = out_l;
                        frame[1] = out_r;

                        rendered_frames += 1;
                        if self.dsp_tap_producer.vacant_len() >= INTERNAL_CHANNELS {
                            let _ = self.dsp_tap_producer.push_slice(&[raw_l, raw_r]);
                        }
                    } else if self.clock.decoder_eof() {
                        if rendered_frames > 0 {
                            self.clock.advance_frames(rendered_frames);
                            rendered_frames = 0;
                        }
                        self.phase = ProcessorPhase::Idle;
                        self.current_gain = 0.0;
                        self.clock.set_state(PlaybackState::Ended);
                        frame[0] = 0.0;
                        frame[1] = 0.0;
                    } else {
                        // Waiting for decoder buffer fill — output silence without advancing clock.
                        frame[0] = 0.0;
                        frame[1] = 0.0;
                    }
                }
                ProcessorPhase::FadingToPause
                | ProcessorPhase::FadingToStop
                | ProcessorPhase::FadingToEmergencyStop => {
                    let step = self.ramp_step_per_frame.max(1e-5);
                    self.current_gain = (self.current_gain - step).max(0.0);
                    if self.current_gain <= step * 0.5 {
                        self.current_gain = 0.0;
                    }

                    let (l, r) = if self.pcm_consumer.occupied_len() >= INTERNAL_CHANNELS {
                        let l = self.pcm_consumer.try_pop().unwrap_or(0.0);
                        let r = self.pcm_consumer.try_pop().unwrap_or(0.0);
                        rendered_frames += 1;
                        (l, r)
                    } else {
                        (0.0, 0.0)
                    };

                    let out_l = l * self.current_gain;
                    let out_r = r * self.current_gain;
                    frame[0] = out_l;
                    frame[1] = out_r;
                    if self.dsp_tap_producer.vacant_len() >= INTERNAL_CHANNELS {
                        let _ = self.dsp_tap_producer.push_slice(&[out_l, out_r]);
                    }

                    if self.current_gain == 0.0 {
                        if rendered_frames > 0 {
                            self.clock.advance_frames(rendered_frames);
                            rendered_frames = 0;
                        }
                        self.current_gain = 0.0;
                        let finished_phase = self.phase;
                        self.phase = ProcessorPhase::Idle;
                        match finished_phase {
                            ProcessorPhase::FadingToPause => {
                                self.clock.set_state(PlaybackState::Paused);
                            }
                            ProcessorPhase::FadingToStop
                            | ProcessorPhase::FadingToEmergencyStop => {
                                self.pcm_consumer.clear();
                                self.clock.set_state(PlaybackState::Stopped);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        if rendered_frames > 0 {
            self.clock.advance_frames(rendered_frames);
        }

        // Mix secondary aux bus (chamber SFX, speech-ducked hum, optional entrainment synth)
        // strictly AFTER DspAudioTap mirroring (prevents VAD self-triggering) and bounded by
        // the master safety volume cap & 150ms emergency safeword fade.
        if let Some(aux) = self.aux_source.as_mut() {
            let emergency_muted = self.control.aux_emergency_muted.load(Ordering::Acquire);
            let target_aux_gain = if emergency_muted {
                0.0
            } else {
                self.clock.volume_cap()
            };
            let aux_step = if emergency_muted {
                let fade_ms = self.control.aux_fade_ms.load(Ordering::Acquire).max(1);
                let fade_frames = (fade_ms as f32 * sample_rate / 1000.0).max(1.0);
                (self.clock.volume_cap().max(0.1)) / fade_frames
            } else {
                max_steady_slew
            };

            let mut scratch = [0.0_f32; 512];
            for chunk in out.chunks_mut(scratch.len()) {
                let even_len = chunk.len() & !1;
                if even_len == 0 {
                    continue;
                }
                let aux_slice = &mut scratch[..even_len];
                aux.observe_dry_stereo_48k(&chunk[..even_len]);
                aux.render_stereo_48k(aux_slice);

                let master_cap = self.clock.volume_cap().clamp(0.0, 1.0);
                for (out_frame, aux_frame) in chunk[..even_len]
                    .chunks_exact_mut(INTERNAL_CHANNELS)
                    .zip(aux_slice.chunks_exact(INTERNAL_CHANNELS))
                {
                    self.aux_gain = move_toward(self.aux_gain, target_aux_gain, aux_step);
                    if emergency_muted && self.aux_gain <= aux_step * 0.5 {
                        self.aux_gain = 0.0;
                    }
                    // Strictly bound combined primary + aux output to the master safety volume cap.
                    out_frame[0] = (out_frame[0] + aux_frame[0] * self.aux_gain)
                        .clamp(-master_cap, master_cap);
                    out_frame[1] = (out_frame[1] + aux_frame[1] * self.aux_gain)
                        .clamp(-master_cap, master_cap);
                }
            }
        }
    }

    fn poll_control_commands(&mut self) {
        if self.control.has_pending_aux.load(Ordering::Acquire)
            && let Ok(mut guard) = self.control.pending_aux.try_lock()
            && let Some(new_aux) = guard.take()
        {
            self.control.has_pending_aux.store(false, Ordering::Release);
            self.aux_source = Some(new_aux);
            self.aux_gain = 0.0;
        }

        if self.control.has_pending_consumer.load(Ordering::Acquire)
            && let Ok(mut guard) = self.control.pending_consumer.try_lock()
            && let Some(new_consumer) = guard.take()
        {
            self.control
                .has_pending_consumer
                .store(false, Ordering::Release);
            self.pcm_consumer = new_consumer;
            self.current_gain = 0.0;
            self.muffle_lp_l = 0.0;
            self.muffle_lp_r = 0.0;
            // Smooth short fade-in after stream swap prevents discontinuity on seek/load.
            let sample_rate = self.clock.sample_rate() as f32;
            let fade_frames = (PLAY_FADE_IN_MS as f32 * sample_rate / 1000.0).max(1.0);
            self.ramp_step_per_frame = self.clock.effective_target_gain() / fade_frames;
            if self.phase == ProcessorPhase::Playing {
                self.clock.set_state(PlaybackState::Playing);
            }
        }

        let seq = self.control.command_seq.load(Ordering::Acquire);
        if seq == self.last_command_seq {
            return;
        }
        self.last_command_seq = seq;

        let mode = AudioTargetMode::from_u8(self.control.desired_mode.load(Ordering::Acquire));
        let fade_ms = self.control.fade_ms.load(Ordering::Acquire);
        let sample_rate = self.clock.sample_rate() as f32;
        let fade_frames = (fade_ms as f32 * sample_rate / 1000.0).max(1.0);

        match mode {
            AudioTargetMode::Playing => {
                let target_gain = self.clock.effective_target_gain();
                self.ramp_step_per_frame =
                    ((target_gain - self.current_gain).abs() / fade_frames).max(1.0 / fade_frames);
                self.phase = ProcessorPhase::Playing;
                self.clock.set_state(PlaybackState::Playing);
            }
            AudioTargetMode::Paused => {
                if self.current_gain <= 1e-6 || fade_ms == 0 {
                    self.current_gain = 0.0;
                    self.phase = ProcessorPhase::Idle;
                    self.clock.set_state(PlaybackState::Paused);
                } else {
                    self.ramp_step_per_frame = self.current_gain / fade_frames;
                    self.phase = ProcessorPhase::FadingToPause;
                }
            }
            AudioTargetMode::Stopped => {
                if self.current_gain <= 1e-6 || fade_ms == 0 {
                    self.current_gain = 0.0;
                    self.pcm_consumer.clear();
                    self.phase = ProcessorPhase::Idle;
                    self.clock.set_state(PlaybackState::Stopped);
                } else {
                    self.ramp_step_per_frame = self.current_gain / fade_frames;
                    self.phase = ProcessorPhase::FadingToStop;
                }
            }
            AudioTargetMode::EmergencyStopped => {
                if self.current_gain <= 1e-6 || fade_ms == 0 {
                    self.current_gain = 0.0;
                    self.pcm_consumer.clear();
                    self.phase = ProcessorPhase::Idle;
                    self.clock.set_state(PlaybackState::Stopped);
                } else {
                    self.ramp_step_per_frame = self.current_gain / fade_frames;
                    self.phase = ProcessorPhase::FadingToEmergencyStop;
                }
            }
        }
    }

    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }
}

/// Adapts canonical 48 kHz stereo rendering to an arbitrary CPAL hardware sample rate and channel count
/// using pre-allocated buffers (zero allocations on the real-time audio thread).
#[cfg(not(target_arch = "wasm32"))]
struct CpalCallbackAdapter {
    processor: AudioOutputProcessor,
    device_rate: u32,
    device_channels: usize,
    resampler: StereoResampler,
    scratch_48k: Vec<f32>,
    scratch_device_stereo: Vec<f32>,
    pending_stereo: Vec<f32>,
    pending_offset: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl CpalCallbackAdapter {
    fn new(processor: AudioOutputProcessor, device_rate: u32, device_channels: usize) -> Self {
        Self {
            processor,
            device_rate: device_rate.max(1),
            device_channels: device_channels.max(1),
            resampler: StereoResampler::new(INTERNAL_SAMPLE_RATE, device_rate),
            scratch_48k: vec![0.0; 4096 * INTERNAL_CHANNELS],
            scratch_device_stereo: Vec::with_capacity(8192 * INTERNAL_CHANNELS),
            pending_stereo: Vec::with_capacity(8192 * INTERNAL_CHANNELS),
            pending_offset: 0,
        }
    }

    fn fill_interleaved_f32(&mut self, output: &mut [f32]) {
        let out_frames = output.len() / self.device_channels;

        if self.device_rate == INTERNAL_SAMPLE_RATE && self.device_channels == INTERNAL_CHANNELS {
            self.processor.render_stereo_48k(output);
            return;
        }

        let mut written_frames = 0;
        while written_frames < out_frames {
            if self.pending_offset + 2 <= self.pending_stereo.len() {
                let l = self.pending_stereo[self.pending_offset];
                let r = self.pending_stereo[self.pending_offset + 1];
                self.pending_offset += 2;
                write_device_frame(output, written_frames, self.device_channels, l, r);
                written_frames += 1;
                continue;
            }

            // Refill pending buffer from canonical 48 kHz processor.
            self.pending_stereo.clear();
            self.pending_offset = 0;

            let needed_out = out_frames - written_frames;
            let src_frames = ((needed_out as f64 * INTERNAL_SAMPLE_RATE as f64
                / self.device_rate as f64)
                .ceil() as usize
                + 4)
            .min(self.scratch_48k.len() / INTERNAL_CHANNELS);

            let slice = &mut self.scratch_48k[..src_frames * INTERNAL_CHANNELS];
            self.processor.render_stereo_48k(slice);

            if self.device_rate == INTERNAL_SAMPLE_RATE {
                self.pending_stereo.extend_from_slice(slice);
            } else {
                self.scratch_device_stereo.clear();
                self.resampler.process_interleaved(
                    slice,
                    INTERNAL_CHANNELS,
                    &mut self.scratch_device_stereo,
                );
                self.pending_stereo
                    .extend_from_slice(&self.scratch_device_stereo);
            }

            if self.pending_stereo.len() < 2 {
                // Safety fallback to prevent infinite loop if resampler produced 0 frames.
                write_device_frame(output, written_frames, self.device_channels, 0.0, 0.0);
                written_frames += 1;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn write_device_frame(output: &mut [f32], frame_idx: usize, channels: usize, l: f32, r: f32) {
    let base = frame_idx * channels;
    match channels {
        1 => output[base] = 0.5 * (l + r),
        2 => {
            output[base] = l;
            output[base + 1] = r;
        }
        _ => {
            output[base] = l;
            output[base + 1] = r;
            for ch in 2..channels {
                output[base + ch] = 0.0;
            }
        }
    }
}

#[inline]
fn move_toward(current: f32, target: f32, max_delta: f32) -> f32 {
    if (target - current).abs() <= max_delta {
        target
    } else if target > current {
        current + max_delta
    } else {
        current - max_delta
    }
}

/// Active CPAL output stream handle (kept alive on the main thread via Bevy `NonSend` resource).
#[cfg(not(target_arch = "wasm32"))]
pub struct CpalOutputEngine {
    _stream: Option<Stream>,
    pub device_sample_rate: u32,
    pub device_channels: u16,
    pub hardware_active: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl CpalOutputEngine {
    /// Attempts to open the system default CPAL output stream. Falls back gracefully to a silent
    /// headless mode if no audio output device is present (e.g., CI servers).
    pub fn start(processor: AudioOutputProcessor) -> Self {
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            warn!(target: "comply::media", "No CPAL output device available; audio running in headless fallback mode");
            return Self {
                _stream: None,
                device_sample_rate: INTERNAL_SAMPLE_RATE,
                device_channels: INTERNAL_CHANNELS as u16,
                hardware_active: false,
            };
        };

        let default_config = match device.default_output_config() {
            Ok(cfg) => cfg,
            Err(err) => {
                warn!(target: "comply::media", error = %err, "Failed to query default CPAL output config");
                return Self {
                    _stream: None,
                    device_sample_rate: INTERNAL_SAMPLE_RATE,
                    device_channels: INTERNAL_CHANNELS as u16,
                    hardware_active: false,
                };
            }
        };

        let sample_format = default_config.sample_format();
        let stream_config: StreamConfig = default_config.into();
        let device_rate = stream_config.sample_rate;
        let device_channels = stream_config.channels;

        let mut adapter =
            CpalCallbackAdapter::new(processor, device_rate, device_channels as usize);
        let err_fn = |err| {
            warn!(target: "comply::media", error = %err, "CPAL audio output stream error");
        };

        let stream_res = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    adapter.fill_interleaved_f32(data);
                },
                err_fn,
                None,
            ),
            SampleFormat::I16 => {
                let mut f32_buf = vec![0.0_f32; 4096 * device_channels as usize];
                device.build_output_stream(
                    &stream_config,
                    move |data: &mut [i16], _| {
                        if f32_buf.len() < data.len() {
                            f32_buf.resize(data.len(), 0.0);
                        }
                        adapter.fill_interleaved_f32(&mut f32_buf[..data.len()]);
                        for (dst, &src) in data.iter_mut().zip(f32_buf.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let mut f32_buf = vec![0.0_f32; 4096 * device_channels as usize];
                device.build_output_stream(
                    &stream_config,
                    move |data: &mut [u16], _| {
                        if f32_buf.len() < data.len() {
                            f32_buf.resize(data.len(), 0.0);
                        }
                        adapter.fill_interleaved_f32(&mut f32_buf[..data.len()]);
                        for (dst, &src) in data.iter_mut().zip(f32_buf.iter()) {
                            let norm = (src.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32;
                            *dst = norm as u16;
                        }
                    },
                    err_fn,
                    None,
                )
            }
            other => {
                warn!(target: "comply::media", ?other, "Unsupported CPAL sample format; running headless");
                return Self {
                    _stream: None,
                    device_sample_rate: device_rate,
                    device_channels,
                    hardware_active: false,
                };
            }
        };

        match stream_res {
            Ok(stream) => match stream.play() {
                Ok(()) => {
                    info!(
                        target: "comply::media",
                        device_rate,
                        device_channels,
                        ?sample_format,
                        "CPAL audio output stream started"
                    );
                    Self {
                        _stream: Some(stream),
                        device_sample_rate: device_rate,
                        device_channels,
                        hardware_active: true,
                    }
                }
                Err(err) => {
                    warn!(target: "comply::media", error = %err, "Failed to start CPAL stream playback");
                    Self {
                        _stream: None,
                        device_sample_rate: device_rate,
                        device_channels,
                        hardware_active: false,
                    }
                }
            },
            Err(err) => {
                warn!(target: "comply::media", error = %err, "Failed to build CPAL output stream");
                Self {
                    _stream: None,
                    device_sample_rate: device_rate,
                    device_channels,
                    hardware_active: false,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp_tap::DspAudioTap;
    use ringbuf::HeapRb;
    use ringbuf::traits::Split;

    #[test]
    fn safety_fade_ramps_smoothly_to_zero_over_150ms_and_mirrors_dsp_tap() {
        let pcm_rb = HeapRb::<f32>::new(48_000 * 4);
        let (mut pcm_prod, pcm_cons) = pcm_rb.split();
        let (tap_prod, dsp_tap) = DspAudioTap::create_pair();
        let tap_cons = dsp_tap.take_consumer().expect("dsp consumer");

        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        clock.set_volume_cap(0.80);
        clock.set_user_gain(1.0);
        let control = Arc::new(AudioCallbackControl::new());

        // Push 1 second of stereo constant signal (L = 1.0, R = -0.5).
        for _ in 0..48_000 {
            let _ = pcm_prod.try_push(1.0);
            let _ = pcm_prod.try_push(-0.5);
        }

        let mut processor =
            AudioOutputProcessor::new(pcm_cons, tap_prod, clock.clone(), control.clone());

        // Start playback and warm up for 100ms (4800 frames) so gain reaches volume_cap (0.80).
        control.request_play(25);
        let mut buf = vec![0.0_f32; 4800 * 2];
        processor.render_stereo_48k(&mut buf);

        let last_l = buf[buf.len() - 2];
        let last_r = buf[buf.len() - 1];
        assert!(
            (last_l - 0.80).abs() < 1e-3,
            "expected capped gain 0.80, got {last_l}"
        );
        assert!(
            (last_r + 0.40).abs() < 1e-3,
            "expected stereo ratio preserved, got {last_r}"
        );
        assert!(tap_cons.occupied_len() >= 4800 * 2);

        // Trigger 150ms emergency safety fade -> 7200 frames at 48 kHz.
        control.request_emergency_fade(150);
        let mut fade_buf = vec![0.0_f32; 7200 * 2];
        processor.render_stereo_48k(&mut fade_buf);

        // Verify monotonic smooth decay (no sudden jump/pop) ending at exact silence.
        let mid_l = fade_buf[(3600 * 2) as usize];
        assert!(
            mid_l > 0.30 && mid_l < 0.50,
            "expected smooth mid-ramp ~0.40, got {mid_l}"
        );
        assert_eq!(fade_buf[fade_buf.len() - 2], 0.0);
        assert_eq!(fade_buf[fade_buf.len() - 1], 0.0);
        assert_eq!(clock.state(), PlaybackState::Stopped);
        assert_eq!(processor.current_gain(), 0.0);
    }

    #[test]
    fn look_away_muffle_lowpass_attenuates_high_frequencies_and_resets_on_emergency() {
        let pcm_rb = HeapRb::<f32>::new(48_000 * 4);
        let (mut pcm_prod, pcm_cons) = pcm_rb.split();
        let (tap_prod, _dsp_tap) = DspAudioTap::create_pair();
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        clock.set_volume_cap(1.0);
        clock.set_user_gain(1.0);
        let control = Arc::new(AudioCallbackControl::new());

        // Push 1s of 4 kHz stereo sine wave.
        for i in 0..48_000 {
            let s = (std::f32::consts::TAU * 4_000.0 * (i as f32) / 48_000.0).sin() * 0.8;
            let _ = pcm_prod.try_push(s);
            let _ = pcm_prod.try_push(s);
        }

        let mut processor = AudioOutputProcessor::new(pcm_cons, tap_prod, clock, control.clone());
        control.request_play(1);

        // Open pass-through at 18 kHz.
        let mut open_buf = vec![0.0_f32; 4800 * 2];
        processor.render_stereo_48k(&mut open_buf);
        let open_rms = (open_buf[2400..].iter().map(|v| v * v).sum::<f32>()
            / (open_buf.len() - 2400) as f32)
            .sqrt();

        // Engage 450 Hz look-away muffle -> substantial high-frequency attenuation.
        control.set_muffle_cutoff_hz(450.0);
        let mut muffle_buf = vec![0.0_f32; 9600 * 2];
        processor.render_stereo_48k(&mut muffle_buf);
        let muffled_rms = (muffle_buf[9600..].iter().map(|v| v * v).sum::<f32>()
            / (muffle_buf.len() - 9600) as f32)
            .sqrt();

        assert!(
            muffled_rms < open_rms * 0.25,
            "450 Hz muffle should strongly attenuate 4 kHz tone: open={open_rms}, muffled={muffled_rms}"
        );

        control.set_muffle_cutoff_hz(260.0);
        control.set_comfort_duck_gain(0.251_188_64);
        assert_eq!(control.muffle_cutoff_hz(), 260.0);
        assert!((control.comfort_duck_gain() - 0.251_188_64).abs() < 1e-5);
        let mut painful_buf = vec![0.0_f32; 9600 * 2];
        processor.render_stereo_48k(&mut painful_buf);
        let painful_rms = (painful_buf[9600..].iter().map(|v| v * v).sum::<f32>()
            / (painful_buf.len() - 9600) as f32)
            .sqrt();
        assert!(
            painful_rms < muffled_rms * 0.45,
            "260 Hz muffle + -12 dB comfort duck must strongly starve media: mild={muffled_rms}, painful={painful_rms}"
        );

        control.request_emergency_fade(150);
        assert_eq!(control.muffle_cutoff_hz(), 18_000.0);
        assert_eq!(control.comfort_duck_gain(), 1.0);
    }
}
