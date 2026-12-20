#[cfg(not(target_arch = "wasm32"))]
use std::sync::Condvar;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicBool;
#[cfg(target_arch = "wasm32")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use comply_safety::{EmergencyEjectEvent, SafetyConfig};
#[cfg(not(target_arch = "wasm32"))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(not(target_arch = "wasm32"))]
use cpal::{SampleFormat, StreamConfig};
use tracing::info;
#[cfg(not(target_arch = "wasm32"))]
use tracing::warn;

/// Minimum meditative breathing cadence tracked (breaths per minute, `0.067 Hz`).
pub const MIN_MEDITATIVE_BPM: f32 = 4.0;

/// Maximum meditative breathing cadence tracked (breaths per minute, `0.133 Hz`).
pub const MAX_MEDITATIVE_BPM: f32 = 8.0;

/// Explicit user-facing privacy statement displayed alongside the Intake Lobby toggle.
pub const MIC_BREATH_PRIVACY_NOTE: &str =
    "Processed strictly in RAM; never recorded or transmitted.";

/// Opt-in configuration for experimental local microphone breath-pacer sync.
///
/// Strictly **off by default** (`enabled = false`). The OS microphone input stream is NEVER
/// initialized unless `enabled && session_active && !safety.emergency_triggered`.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MicBreathSyncConfig {
    /// Explicit user opt-in toggle from Intake Lobby (off by default).
    pub enabled: bool,
    /// Controlled by `comply_director`: `true` only during active `ConditioningActive` playback.
    pub session_active: bool,
}

impl MicBreathSyncConfig {
    #[inline]
    pub const fn should_capture(&self, emergency_triggered: bool) -> bool {
        self.enabled && self.session_active && !emergency_triggered
    }
}

/// Real-time RAM-only microphone breath-envelope telemetry consumed by `comply_director::pacing`.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct MicBreathTelemetry {
    /// `true` while a live `cpal` microphone input stream is currently open.
    pub stream_open: bool,
    /// `true` when clean slow meditative breathing (`4–8` BPM) is detected above the noise floor.
    pub signal_valid: bool,
    /// Normalized breath phase (`0.0` calm trough -> `1.0` slow exhalation/inhalation crest).
    pub breath_phase: f32,
    /// Smooth fallback blend weight (`0.0` use timed pacer -> `1.0` track live microphone breath).
    pub confidence: f32,
    /// Estimated breathing rate in breaths/min when locked (`4.0..=8.0`), or `0.0` during fallback.
    pub estimated_bpm: f32,
    /// Optional concise static status reason if microphone initialization fails.
    pub last_error: Option<&'static str>,
}

impl Default for MicBreathTelemetry {
    fn default() -> Self {
        Self {
            stream_open: false,
            signal_valid: false,
            breath_phase: 0.0,
            confidence: 0.0,
            estimated_bpm: 0.0,
            last_error: None,
        }
    }
}

/// Pure-Rust, zero-allocation RAM-only breath-envelope processor tuned to slow meditative cadence
/// (`4–8` breaths/min, i.e., `0.067–0.133 Hz`).
///
/// Raw microphone samples are reduced immediately to scalar RMS energy and discarded—no PCM audio
/// is ever stored, buffered for playback, written to disk, or transmitted over any network.
#[derive(Debug, Clone)]
pub struct BreathEnvelopeProcessor {
    sample_rate: f32,
    /// Fast low-pass breath envelope (`tau = 0.40s`, cutoff `~0.40 Hz`) removing hiss & speech transients.
    fast_env: f32,
    /// Very slow baseline / room-floor tracker (`tau = 14.0s`) removing steady fan/HVAC hum.
    slow_floor: f32,
    /// Adaptive dynamic range peak tracker (`tau_decay = 16.0s`).
    rolling_peak: f32,
    /// Tracks excessive high-rate envelope chatter/noise (rejects speech & erratic background noise).
    chatter_rate: f32,
    prev_above_mid: bool,
    elapsed_secs: f64,
    last_rising_crossing_secs: Option<f64>,
    smoothed_period_secs: f32,
    valid_cycle_count: u32,
    smoothed_phase: f32,
    confidence: f32,
    initialized: bool,
}

impl BreathEnvelopeProcessor {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: (sample_rate.max(8_000)) as f32,
            fast_env: 0.0,
            slow_floor: 0.0,
            rolling_peak: 0.0,
            chatter_rate: 0.0,
            prev_above_mid: false,
            elapsed_secs: 0.0,
            last_rising_crossing_secs: None,
            smoothed_period_secs: 10.0, // 6.0 BPM neutral meditative prior
            valid_cycle_count: 0,
            smoothed_phase: 0.0,
            confidence: 0.0,
            initialized: false,
        }
    }

    pub fn reset(&mut self) {
        let sr = self.sample_rate as u32;
        *self = Self::new(sr);
    }

    /// Processes an interleaved PCM chunk purely in RAM and returns updated [`MicBreathTelemetry`].
    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize) -> MicBreathTelemetry {
        let ch = channels.max(1);
        let frames = samples.len() / ch;
        if frames == 0 {
            return self.snapshot(true);
        }

        // Compute scalar chunk RMS (mono fold) and immediately discard raw audio samples.
        let mut sum_sq = 0.0_f64;
        for frame in samples.chunks_exact(ch) {
            let mut mono = 0.0_f32;
            for &s in frame {
                if s.is_finite() {
                    mono += s;
                }
            }
            mono /= ch as f32;
            sum_sq += (mono as f64) * (mono as f64);
        }
        let rms = (sum_sq / frames as f64).sqrt() as f32;
        let dt = (frames as f32) / self.sample_rate;
        self.step_rms(rms, dt)
    }

    /// Advances the breath-envelope filter with one chunk scalar `rms` over `dt` seconds.
    pub fn step_rms(&mut self, rms: f32, dt: f32) -> MicBreathTelemetry {
        let dt = if dt.is_finite() {
            dt.clamp(1e-4, 0.5)
        } else {
            1e-4
        };
        let rms = if rms.is_finite() { rms.max(0.0) } else { 0.0 };
        self.elapsed_secs += dt as f64;

        if !self.initialized {
            self.fast_env = rms;
            self.slow_floor = rms;
            self.rolling_peak = rms;
            self.initialized = true;
            return self.snapshot(true);
        }

        // 1. Low-pass breath envelope (`tau = 0.40s` -> ~0.40 Hz) smooths breath rush into a clean wave.
        let fast_alpha = 1.0 - (-dt / 0.40).exp();
        let prev_fast = self.fast_env;
        self.fast_env += (rms - self.fast_env) * fast_alpha;

        // Track slow ambient floor (`tau = 14.0s`) and peak envelope (`attack = 0.5s`, `decay = 16.0s`).
        let floor_tau = if self.fast_env < self.slow_floor {
            2.5
        } else {
            14.0
        };
        let floor_alpha = 1.0 - (-dt / floor_tau).exp();
        self.slow_floor += (self.fast_env - self.slow_floor) * floor_alpha;

        let peak_tau = if self.fast_env > self.rolling_peak {
            0.35
        } else {
            16.0
        };
        let peak_alpha = 1.0 - (-dt / peak_tau).exp();
        self.rolling_peak += (self.fast_env - self.rolling_peak) * peak_alpha;

        // 2. Detect silence, clipping, or rapid broadband noise/chatter for graceful timed fallback.
        let dynamic_span = (self.rolling_peak - self.slow_floor).max(0.0);
        let is_too_quiet = dynamic_span < 0.005 || self.rolling_peak < 0.006;
        let is_clipping_or_loud = rms > 0.60 || self.slow_floor > 0.35;

        // Measure high-frequency envelope jitter (rapid jumps > expected slow meditative slew).
        let env_slope = (self.fast_env - prev_fast).abs() / dt;
        let normalized_slope = env_slope / dynamic_span.max(0.01);
        let jitter_sample = if normalized_slope > 2.2 { 1.0 } else { 0.0 };
        let jitter_alpha = 1.0 - (-dt / 2.0).exp();
        self.chatter_rate += (jitter_sample - self.chatter_rate) * jitter_alpha;
        let is_noisy = self.chatter_rate > 0.35;

        // 3. Normalized breath wave (`0.0..=1.0`) & rising-edge cadence estimation (`4–8` BPM).
        let midpoint = self.slow_floor + dynamic_span * 0.45;
        let above_mid = !is_too_quiet && self.fast_env > midpoint;
        if above_mid && !self.prev_above_mid {
            if let Some(prev_t) = self.last_rising_crossing_secs {
                let period = (self.elapsed_secs - prev_t) as f32;
                // Meditative breath cadence window: 4.0..=8.5 BPM => period 7.05s..=15.0s
                // (accept slightly wider 5.5s..=17.0s while tracking to lock gracefully).
                if (5.5..=17.0).contains(&period) {
                    self.smoothed_period_secs += (period - self.smoothed_period_secs) * 0.35;
                    self.valid_cycle_count = self.valid_cycle_count.saturating_add(1);
                } else if period < 3.0 {
                    // Rapid speech/tapping oscillation -> invalidate breath lock immediately.
                    self.valid_cycle_count = 0;
                    self.chatter_rate = (self.chatter_rate + 0.45).min(1.0);
                }
            }
            self.last_rising_crossing_secs = Some(self.elapsed_secs);
        }
        self.prev_above_mid = above_mid;

        // Expire stale lock if no breath crest arrived within 18 seconds.
        let stale_cycle = self
            .last_rising_crossing_secs
            .is_some_and(|t| (self.elapsed_secs - t) > 18.0);
        if stale_cycle {
            self.valid_cycle_count = 0;
        }

        let target_phase = if dynamic_span > 1e-4 && !is_too_quiet {
            ((self.fast_env - self.slow_floor) / dynamic_span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let phase_alpha = 1.0 - (-dt / 0.25).exp();
        self.smoothed_phase += (target_phase - self.smoothed_phase) * phase_alpha;

        // 4. Confidence rises smoothly once clean meditative breathing is present; drops on noise/silence.
        let bpm = 60.0 / self.smoothed_period_secs.max(1.0);
        let in_meditative_band = (3.5..=9.5).contains(&bpm);
        let clean_signal = !is_too_quiet && !is_clipping_or_loud && !is_noisy && !stale_cycle;
        let target_conf = if clean_signal && in_meditative_band {
            if self.valid_cycle_count >= 1 {
                1.0
            } else {
                // Early responsive engagement on first clean slow exhalation swell.
                0.70
            }
        } else {
            0.0
        };
        let conf_tau = if target_conf > self.confidence {
            1.4
        } else {
            0.8
        };
        let conf_alpha = 1.0 - (-dt / conf_tau).exp();
        self.confidence += (target_conf - self.confidence) * conf_alpha;

        self.snapshot(true)
    }

    pub fn snapshot(&self, stream_open: bool) -> MicBreathTelemetry {
        let clamped_bpm = (60.0 / self.smoothed_period_secs.max(1.0))
            .clamp(MIN_MEDITATIVE_BPM, MAX_MEDITATIVE_BPM);
        let signal_valid = stream_open && self.confidence >= 0.30;
        MicBreathTelemetry {
            stream_open,
            signal_valid,
            breath_phase: self.smoothed_phase.clamp(0.0, 1.0),
            confidence: self.confidence.clamp(0.0, 1.0),
            estimated_bpm: if signal_valid { clamped_bpm } else { 0.0 },
            last_error: None,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct ActiveMicCapture {
    stop_flag: Arc<AtomicBool>,
    stop_condvar: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ActiveMicCapture {
    fn signal_stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        let (lock, cvar) = &*self.stop_condvar;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cvar.notify_all();
        }
    }

    fn stop_nonblocking(&mut self) {
        self.signal_stop();
        // Detach handle so emergency eject in PreUpdate never blocks on an OS audio driver teardown.
        let _ = self.thread.take();
    }

    fn stop_and_join(&mut self) {
        self.signal_stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ActiveMicCapture {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

/// Manages on-demand opening and immediate teardown of the local `cpal` (native) or
/// RAM-only Web Audio `getUserMedia` (`wasm32`) microphone stream.
///
/// Guarantees zero microphone initialization when `MicBreathSyncConfig.enabled == false`.
#[derive(Resource)]
pub struct MicBreathRuntime {
    shared_telemetry: Arc<Mutex<MicBreathTelemetry>>,
    #[cfg(not(target_arch = "wasm32"))]
    active: Option<ActiveMicCapture>,
    #[cfg(target_arch = "wasm32")]
    capture_epoch: Arc<AtomicU64>,
    #[cfg(target_arch = "wasm32")]
    active_web: bool,
    /// Test hook: when `true`, skips real OS audio hardware initialization while exercising exact lifecycle.
    headless_no_hardware: bool,
    simulated_open: bool,
}

impl Default for MicBreathRuntime {
    fn default() -> Self {
        Self::new(false)
    }
}

impl MicBreathRuntime {
    pub fn new(headless_no_hardware: bool) -> Self {
        Self {
            shared_telemetry: Arc::new(Mutex::new(MicBreathTelemetry::default())),
            #[cfg(not(target_arch = "wasm32"))]
            active: None,
            #[cfg(target_arch = "wasm32")]
            capture_epoch: Arc::new(AtomicU64::new(0)),
            #[cfg(target_arch = "wasm32")]
            active_web: false,
            headless_no_hardware,
            simulated_open: false,
        }
    }

    pub fn is_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.active.is_some() || self.simulated_open
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.active_web || self.simulated_open
        }
    }

    pub fn start_if_needed(&mut self) {
        if self.is_open() {
            return;
        }
        if self.headless_no_hardware {
            self.simulated_open = true;
            if let Ok(mut guard) = self.shared_telemetry.lock() {
                guard.stream_open = true;
                guard.last_error = None;
            }
            return;
        }

        #[cfg(target_arch = "wasm32")]
        {
            let epoch = self.capture_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            self.active_web = true;
            web_mic::spawn_web_mic_capture(
                epoch,
                Arc::clone(&self.capture_epoch),
                Arc::clone(&self.shared_telemetry),
            );
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop_condvar = Arc::new((Mutex::new(false), Condvar::new()));
            let shared = Arc::clone(&self.shared_telemetry);

            let sf = Arc::clone(&stop_flag);
            let sc = Arc::clone(&stop_condvar);
            let thread = thread::Builder::new()
                .name("comply-mic-breath".into())
                .spawn(move || {
                    run_cpal_mic_capture_loop(sf, sc, shared);
                });

            match thread {
                Ok(handle) => {
                    self.active = Some(ActiveMicCapture {
                        stop_flag,
                        stop_condvar,
                        thread: Some(handle),
                    });
                    info!(
                        target: "comply::dsp",
                        "Opened on-demand RAM-only local microphone breath-pacer stream"
                    );
                }
                Err(err) => {
                    warn!(
                        target: "comply::dsp",
                        error = %err,
                        "Failed to spawn microphone breath-pacer thread; falling back to timed pacing"
                    );
                    if let Ok(mut guard) = self.shared_telemetry.lock() {
                        *guard = MicBreathTelemetry {
                            last_error: Some("Mic capture thread unavailable"),
                            ..Default::default()
                        };
                    }
                }
            }
        }
    }

    /// Immediately closes and drops the input stream (`cpal` / browser `MediaStreamTrack::stop()`, zero residual capture).
    /// Non-blocking on the caller thread so `PreUpdate` emergency safeword eject stays 0ms.
    pub fn stop_immediately(&mut self) {
        let was_open = self.is_open();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mut active) = self.active.take() {
            active.stop_nonblocking();
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.capture_epoch.fetch_add(1, Ordering::SeqCst);
            web_mic::teardown_active_web_mic();
            self.active_web = false;
        }
        self.simulated_open = false;
        if let Ok(mut guard) = self.shared_telemetry.lock() {
            *guard = MicBreathTelemetry::default();
        }
        if was_open {
            info!(
                target: "comply::dsp",
                "Closed local microphone breath-pacer stream immediately"
            );
        }
    }

    pub fn latest_telemetry(&self) -> MicBreathTelemetry {
        self.shared_telemetry.lock().map(|g| *g).unwrap_or_default()
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for MicBreathRuntime {
    fn drop(&mut self) {
        self.stop_immediately();
    }
}

#[cfg(target_arch = "wasm32")]
mod web_mic {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use js_sys::{Array, Object, Reflect};
    use tracing::{info, warn};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    use super::{BreathEnvelopeProcessor, MicBreathTelemetry};

    const MIC_RMS_WORKLET_JS: &str = r#"
class ComplyMicRmsProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this._sumSq = 0;
    this._count = 0;
  }
  process(inputs) {
    const input = inputs[0];
    if (input && input.length > 0 && input[0]) {
      const ch = input[0];
      let s = 0;
      for (let i = 0; i < ch.length; i++) {
        const v = ch[i];
        s += v * v;
      }
      this._sumSq += s;
      this._count += ch.length;
      if (this._count >= 2048) {
        const rms = Math.sqrt(this._sumSq / this._count);
        this.port.postMessage([rms, this._count]);
        this._sumSq = 0;
        this._count = 0;
      }
    }
    return true;
  }
}
registerProcessor("comply-mic-rms-worklet", ComplyMicRmsProcessor);
"#;

    enum WebMicProcessor {
        Worklet {
            node: web_sys::AudioWorkletNode,
            port: web_sys::MessagePort,
            _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
            blob_url: String,
        },
        Script {
            node: web_sys::ScriptProcessorNode,
            _onaudioprocess: Closure<dyn FnMut(web_sys::AudioProcessingEvent)>,
        },
    }

    struct ActiveWebMic {
        stream: web_sys::MediaStream,
        ctx: web_sys::AudioContext,
        source: web_sys::MediaStreamAudioSourceNode,
        silent_gain: web_sys::GainNode,
        processor: WebMicProcessor,
    }

    thread_local! {
        static ACTIVE_WEB_MIC: RefCell<Option<ActiveWebMic>> = const { RefCell::new(None) };
    }

    fn stop_all_stream_tracks(stream: &web_sys::MediaStream) {
        let tracks = stream.get_tracks();
        for i in 0..tracks.length() {
            if let Ok(track) = tracks.get(i).dyn_into::<web_sys::MediaStreamTrack>() {
                track.stop();
            }
        }
    }

    pub(super) fn teardown_active_web_mic() {
        let active = ACTIVE_WEB_MIC.with(|slot| slot.borrow_mut().take());
        if let Some(active) = active {
            // Stop MediaStreamTracks FIRST so the browser mic indicator extinguishes immediately.
            stop_all_stream_tracks(&active.stream);

            let _ = active.source.disconnect();
            match active.processor {
                WebMicProcessor::Worklet {
                    node,
                    port,
                    _onmessage,
                    blob_url,
                } => {
                    port.set_onmessage(None);
                    let _ = node.disconnect();
                    let _ = web_sys::Url::revoke_object_url(&blob_url);
                }
                WebMicProcessor::Script {
                    node,
                    _onaudioprocess,
                } => {
                    node.set_onaudioprocess(None);
                    let _ = node.disconnect();
                }
            }
            let _ = active.silent_gain.disconnect();
            let _ = active.ctx.close();
        }
    }

    fn set_error_if_current(
        epoch: u64,
        epoch_atom: &AtomicU64,
        shared: &Mutex<MicBreathTelemetry>,
        msg: &'static str,
    ) {
        if epoch_atom.load(Ordering::Acquire) == epoch
            && let Ok(mut g) = shared.lock()
        {
            *g = MicBreathTelemetry {
                last_error: Some(msg),
                ..Default::default()
            };
        }
    }

    fn build_worklet_blob_url() -> Result<String, JsValue> {
        let parts = Array::new();
        parts.push(&JsValue::from_str(MIC_RMS_WORKLET_JS));
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type("application/javascript");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &bag)?;
        web_sys::Url::create_object_url_with_blob(&blob)
    }

    pub(super) fn spawn_web_mic_capture(
        epoch: u64,
        epoch_atom: Arc<AtomicU64>,
        shared: Arc<Mutex<MicBreathTelemetry>>,
    ) {
        set_error_if_current(
            epoch,
            &epoch_atom,
            &shared,
            "Requesting browser microphone permission...",
        );

        spawn_local(async move {
            let Some(window) = web_sys::window() else {
                set_error_if_current(epoch, &epoch_atom, &shared, "Browser window unavailable");
                return;
            };
            let Ok(media_devices) = window.navigator().media_devices() else {
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Browser microphone API unavailable (requires HTTPS or localhost)",
                );
                return;
            };

            let audio_opts = Object::new();
            let _ = Reflect::set(
                &audio_opts,
                &JsValue::from_str("echoCancellation"),
                &JsValue::FALSE,
            );
            let _ = Reflect::set(
                &audio_opts,
                &JsValue::from_str("noiseSuppression"),
                &JsValue::FALSE,
            );
            let _ = Reflect::set(
                &audio_opts,
                &JsValue::from_str("autoGainControl"),
                &JsValue::FALSE,
            );

            let constraints = web_sys::MediaStreamConstraints::new();
            constraints.set_audio(&audio_opts);
            constraints.set_video(&JsValue::FALSE);

            let Ok(promise) = media_devices.get_user_media_with_constraints(&constraints) else {
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Microphone capture request failed",
                );
                return;
            };

            let stream_js = match JsFuture::from(promise).await {
                Ok(val) => val,
                Err(err) => {
                    warn!(target: "comply::dsp", ?err, "Browser getUserMedia rejected; using timed pacer");
                    set_error_if_current(
                        epoch,
                        &epoch_atom,
                        &shared,
                        "Microphone permission denied or unavailable; using timed pacer",
                    );
                    return;
                }
            };

            let Ok(stream) = stream_js.dyn_into::<web_sys::MediaStream>() else {
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Invalid MediaStream returned by browser",
                );
                return;
            };

            // If user toggled off or hit Safeword while browser permission prompt was open, stop tracks immediately!
            if epoch_atom.load(Ordering::Acquire) != epoch {
                stop_all_stream_tracks(&stream);
                return;
            }

            let Ok(ctx) = web_sys::AudioContext::new() else {
                stop_all_stream_tracks(&stream);
                set_error_if_current(epoch, &epoch_atom, &shared, "Web AudioContext unavailable");
                return;
            };
            let _ = ctx.resume();

            let sample_rate = ctx.sample_rate().max(8_000.0) as u32;
            let sample_rate_f32 = sample_rate as f32;

            let Ok(source) = ctx.create_media_stream_source(&stream) else {
                stop_all_stream_tracks(&stream);
                let _ = ctx.close();
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Failed creating MediaStreamAudioSourceNode",
                );
                return;
            };

            let Ok(silent_gain) = ctx.create_gain() else {
                stop_all_stream_tracks(&stream);
                let _ = ctx.close();
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Failed creating silent GainNode",
                );
                return;
            };
            silent_gain.gain().set_value(0.0);
            if silent_gain
                .connect_with_audio_node(&ctx.destination())
                .is_err()
            {
                stop_all_stream_tracks(&stream);
                let _ = ctx.close();
                set_error_if_current(
                    epoch,
                    &epoch_atom,
                    &shared,
                    "Failed routing silent microphone monitor sink",
                );
                return;
            }

            // Prefer off-main-thread AudioWorklet computing only scalar RMS in RAM.
            let mut worklet_handle: Option<WebMicProcessor> = None;
            if let Ok(blob_url) = build_worklet_blob_url() {
                let mut registered = false;
                if let Ok(worklet) = ctx.audio_worklet()
                    && let Ok(add_promise) = worklet.add_module(&blob_url)
                {
                    registered = JsFuture::from(add_promise).await.is_ok();
                }

                // Re-check epoch after async addModule await!
                if epoch_atom.load(Ordering::Acquire) != epoch {
                    let _ = web_sys::Url::revoke_object_url(&blob_url);
                    let _ = source.disconnect();
                    let _ = silent_gain.disconnect();
                    stop_all_stream_tracks(&stream);
                    let _ = ctx.close();
                    return;
                }

                if registered
                    && let Ok(node) = web_sys::AudioWorkletNode::new(&ctx, "comply-mic-rms-worklet")
                    && let Ok(port) = node.port()
                    && source.connect_with_audio_node(&node).is_ok()
                    && node.connect_with_audio_node(&silent_gain).is_ok()
                {
                    let mut proc = BreathEnvelopeProcessor::new(sample_rate);
                    let shared_c = Arc::clone(&shared);
                    let epoch_c = Arc::clone(&epoch_atom);
                    let onmessage = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
                        if epoch_c.load(Ordering::Acquire) != epoch {
                            return;
                        }
                        let data = ev.data();
                        if !Array::is_array(&data) {
                            return;
                        }
                        let arr = Array::from(&data);
                        let rms = arr.get(0).as_f64().unwrap_or(0.0) as f32;
                        let frames = arr.get(1).as_f64().unwrap_or(2048.0).max(1.0) as f32;
                        let dt = frames / sample_rate_f32;
                        let snap = proc.step_rms(rms, dt);
                        if let Ok(mut out) = shared_c.try_lock() {
                            *out = snap;
                        }
                    })
                        as Box<dyn FnMut(web_sys::MessageEvent)>);
                    port.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
                    worklet_handle = Some(WebMicProcessor::Worklet {
                        node,
                        port,
                        _onmessage: onmessage,
                        blob_url,
                    });
                } else {
                    let _ = web_sys::Url::revoke_object_url(&blob_url);
                }
            }

            let processor = match worklet_handle {
                Some(h) => h,
                None => {
                    // Fallback to ScriptProcessorNode if AudioWorklet is blocked/unavailable.
                    let Ok(script_node) = ctx
                        .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(
                            2048, 1, 1,
                        )
                    else {
                        let _ = source.disconnect();
                        let _ = silent_gain.disconnect();
                        stop_all_stream_tracks(&stream);
                        let _ = ctx.close();
                        set_error_if_current(
                            epoch,
                            &epoch_atom,
                            &shared,
                            "Web Audio processor unavailable for microphone sync",
                        );
                        return;
                    };
                    if source.connect_with_audio_node(&script_node).is_err()
                        || script_node.connect_with_audio_node(&silent_gain).is_err()
                    {
                        let _ = script_node.disconnect();
                        let _ = source.disconnect();
                        let _ = silent_gain.disconnect();
                        stop_all_stream_tracks(&stream);
                        let _ = ctx.close();
                        set_error_if_current(
                            epoch,
                            &epoch_atom,
                            &shared,
                            "Failed wiring fallback microphone ScriptProcessorNode",
                        );
                        return;
                    }

                    let mut proc = BreathEnvelopeProcessor::new(sample_rate);
                    let mut mono_scratch = vec![0.0_f32; 2048];
                    let shared_c = Arc::clone(&shared);
                    let epoch_c = Arc::clone(&epoch_atom);
                    let onaudioprocess =
                        Closure::wrap(Box::new(move |ev: web_sys::AudioProcessingEvent| {
                            if epoch_c.load(Ordering::Acquire) != epoch {
                                return;
                            }
                            let Ok(input_buf) = ev.input_buffer() else {
                                return;
                            };
                            let len = input_buf.length() as usize;
                            if len == 0 {
                                return;
                            }
                            if mono_scratch.len() != len {
                                mono_scratch.resize(len, 0.0);
                            }
                            if input_buf.copy_from_channel(&mut mono_scratch, 0).is_ok() {
                                let snap = proc.push_interleaved(&mono_scratch, 1);
                                if let Ok(mut out) = shared_c.try_lock() {
                                    *out = snap;
                                }
                            }
                        })
                            as Box<dyn FnMut(web_sys::AudioProcessingEvent)>);
                    script_node.set_onaudioprocess(Some(onaudioprocess.as_ref().unchecked_ref()));
                    WebMicProcessor::Script {
                        node: script_node,
                        _onaudioprocess: onaudioprocess,
                    }
                }
            };

            if epoch_atom.load(Ordering::Acquire) != epoch {
                stop_all_stream_tracks(&stream);
                let _ = source.disconnect();
                match processor {
                    WebMicProcessor::Worklet {
                        node,
                        port,
                        blob_url,
                        ..
                    } => {
                        port.set_onmessage(None);
                        let _ = node.disconnect();
                        let _ = web_sys::Url::revoke_object_url(&blob_url);
                    }
                    WebMicProcessor::Script { node, .. } => {
                        node.set_onaudioprocess(None);
                        let _ = node.disconnect();
                    }
                }
                let _ = silent_gain.disconnect();
                let _ = ctx.close();
                return;
            }

            teardown_active_web_mic();
            ACTIVE_WEB_MIC.with(|slot| {
                *slot.borrow_mut() = Some(ActiveWebMic {
                    stream,
                    ctx,
                    source,
                    silent_gain,
                    processor,
                });
            });

            if let Ok(mut g) = shared.lock() {
                g.stream_open = true;
                g.last_error = None;
            }
            info!(
                target: "comply::dsp",
                sample_rate,
                "Opened on-demand RAM-only browser microphone breath-pacer stream"
            );
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_cpal_mic_capture_loop(
    stop_flag: Arc<AtomicBool>,
    stop_condvar: Arc<(Mutex<bool>, Condvar)>,
    shared: Arc<Mutex<MicBreathTelemetry>>,
) {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        warn!(
            target: "comply::dsp",
            "No default microphone input device found; using timed breathing pacer fallback"
        );
        if let Ok(mut g) = shared.lock() {
            *g = MicBreathTelemetry {
                last_error: Some("No microphone device detected"),
                ..Default::default()
            };
        }
        return;
    };

    let Ok(default_cfg) = device.default_input_config() else {
        warn!(
            target: "comply::dsp",
            "Failed to query default microphone config; using timed breathing pacer fallback"
        );
        if let Ok(mut g) = shared.lock() {
            *g = MicBreathTelemetry {
                last_error: Some("Unsupported microphone format"),
                ..Default::default()
            };
        }
        return;
    };

    let sample_rate = default_cfg.sample_rate();
    let channels = (default_cfg.channels() as usize).max(1);
    let stream_cfg: StreamConfig = default_cfg.clone().into();
    let sample_rate_f32 = sample_rate.max(8_000) as f32;

    let err_fn = |err| {
        warn!(target: "comply::dsp", error = %err, "Microphone input stream callback error");
    };

    let stream = match default_cfg.sample_format() {
        SampleFormat::F32 => {
            let mut proc = BreathEnvelopeProcessor::new(sample_rate);
            let shared_c = Arc::clone(&shared);
            let stop_c = Arc::clone(&stop_flag);
            device.build_input_stream(
                &stream_cfg,
                move |data: &[f32], _| {
                    if stop_c.load(Ordering::Acquire) {
                        return;
                    }
                    let snap = proc.push_interleaved(data, channels);
                    if let Ok(mut out) = shared_c.try_lock() {
                        *out = snap;
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let mut proc = BreathEnvelopeProcessor::new(sample_rate);
            let shared_c = Arc::clone(&shared);
            let stop_c = Arc::clone(&stop_flag);
            device.build_input_stream(
                &stream_cfg,
                move |data: &[i16], _| {
                    if stop_c.load(Ordering::Acquire) {
                        return;
                    }
                    let frames = data.len() / channels;
                    if frames == 0 {
                        return;
                    }
                    let mut sum_sq = 0.0_f64;
                    let inv_scale = 1.0 / (i16::MAX as f32 * channels as f32);
                    for frame in data.chunks_exact(channels) {
                        let mut mono = 0.0_f32;
                        for &s in frame {
                            mono += s as f32;
                        }
                        mono *= inv_scale;
                        sum_sq += (mono as f64) * (mono as f64);
                    }
                    let rms = (sum_sq / frames as f64).sqrt() as f32;
                    let dt = frames as f32 / sample_rate_f32;
                    let snap = proc.step_rms(rms, dt);
                    if let Ok(mut out) = shared_c.try_lock() {
                        *out = snap;
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let mut proc = BreathEnvelopeProcessor::new(sample_rate);
            let shared_c = Arc::clone(&shared);
            let stop_c = Arc::clone(&stop_flag);
            device.build_input_stream(
                &stream_cfg,
                move |data: &[u16], _| {
                    if stop_c.load(Ordering::Acquire) {
                        return;
                    }
                    let frames = data.len() / channels;
                    if frames == 0 {
                        return;
                    }
                    let mut sum_sq = 0.0_f64;
                    let inv_u16 = 2.0 / u16::MAX as f32;
                    let inv_ch = 1.0 / channels as f32;
                    for frame in data.chunks_exact(channels) {
                        let mut mono = 0.0_f32;
                        for &s in frame {
                            mono += (s as f32) * inv_u16 - 1.0;
                        }
                        mono *= inv_ch;
                        sum_sq += (mono as f64) * (mono as f64);
                    }
                    let rms = (sum_sq / frames as f64).sqrt() as f32;
                    let dt = frames as f32 / sample_rate_f32;
                    let snap = proc.step_rms(rms, dt);
                    if let Ok(mut out) = shared_c.try_lock() {
                        *out = snap;
                    }
                },
                err_fn,
                None,
            )
        }
        _ => {
            if let Ok(mut g) = shared.lock() {
                *g = MicBreathTelemetry {
                    last_error: Some("Unsupported microphone sample format"),
                    ..Default::default()
                };
            }
            return;
        }
    };

    let Ok(stream) = stream else {
        warn!(target: "comply::dsp", "Failed to build microphone input stream");
        if let Ok(mut g) = shared.lock() {
            *g = MicBreathTelemetry {
                last_error: Some("Microphone stream build failed"),
                ..Default::default()
            };
        }
        return;
    };

    if stream.play().is_err() {
        warn!(target: "comply::dsp", "Failed to start microphone input stream");
        if let Ok(mut g) = shared.lock() {
            *g = MicBreathTelemetry {
                last_error: Some("Microphone stream start failed"),
                ..Default::default()
            };
        }
        return;
    }

    if let Ok(mut g) = shared.lock() {
        g.stream_open = true;
        g.last_error = None;
    }

    // Sleep cleanly on condvar until stopped (zero busy-wait CPU overhead).
    let (lock, cvar) = &*stop_condvar;
    if let Ok(mut stopped) = lock.lock() {
        while !*stopped && !stop_flag.load(Ordering::Acquire) {
            let Ok((guard, _)) = cvar.wait_timeout(stopped, Duration::from_millis(50)) else {
                break;
            };
            stopped = guard;
        }
    }

    // Explicitly drop `stream` right here so the OS microphone handle closes immediately.
    drop(stream);
    if let Ok(mut g) = shared.lock() {
        *g = MicBreathTelemetry::default();
    }
}

/// Immediately closes the microphone input stream in `PreUpdate` upon `EmergencyEjectEvent`.
pub(crate) fn handle_emergency_eject_mic(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    safety: Res<SafetyConfig>,
    mut config: ResMut<MicBreathSyncConfig>,
    mut runtime: ResMut<MicBreathRuntime>,
    mut telemetry: ResMut<MicBreathTelemetry>,
) {
    let mut fired = false;
    for _ in eject_events.read() {
        fired = true;
    }
    if fired || safety.emergency_triggered {
        config.session_active = false;
        runtime.stop_immediately();
        *telemetry = MicBreathTelemetry::default();
    }
}

/// Manages on-demand mic stream open/close and publishes RAM-only breath telemetry each frame.
pub(crate) fn sync_mic_breath_stream(
    safety: Res<SafetyConfig>,
    config: Res<MicBreathSyncConfig>,
    mut runtime: ResMut<MicBreathRuntime>,
    mut telemetry: ResMut<MicBreathTelemetry>,
) {
    if config.should_capture(safety.emergency_triggered) {
        runtime.start_if_needed();
        *telemetry = runtime.latest_telemetry();
    } else {
        if runtime.is_open() {
            runtime.stop_immediately();
        }
        *telemetry = MicBreathTelemetry::default();
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use bevy::app::App;
    use comply_safety::{ComplySafetyPlugin, EmergencyEjectEvent, ProfilePath};

    use super::*;
    use crate::ComplyDspPlugin;

    #[test]
    fn breath_envelope_locks_onto_slow_6bpm_exhalations_and_tracks_phase() {
        let mut proc = BreathEnvelopeProcessor::new(48_000);
        let dt = 0.05_f32; // 20 Hz RMS updates
        let freq_hz = 0.10_f32; // 6.0 breaths/min (10.0s cycle)

        let mut phase_at_peak = 0.0_f32;
        let mut phase_at_trough = 1.0_f32;
        let mut last_snap = MicBreathTelemetry::default();

        // Simulate 32 seconds (~3 full meditative breaths) with slight room hum floor (0.01) + breath swell (0.09).
        for step in 0..640 {
            let t = (step as f32) * dt;
            let breath_wave = 0.5 - 0.5 * (TAU * freq_hz * t).cos();
            let rms = 0.01 + 0.09 * breath_wave;
            last_snap = proc.step_rms(rms, dt);

            // Sample after warmup (20s..30s).
            if (t - 25.0).abs() < 0.03 {
                phase_at_peak = last_snap.breath_phase;
            }
            if (t - 30.0).abs() < 0.03 {
                phase_at_trough = last_snap.breath_phase;
            }
        }

        assert!(
            last_snap.signal_valid,
            "6 BPM meditative breathing should lock signal_valid (conf={})",
            last_snap.confidence
        );
        assert!(
            (5.2..=6.8).contains(&last_snap.estimated_bpm),
            "expected ~6.0 BPM estimate, got {}",
            last_snap.estimated_bpm
        );
        assert!(
            phase_at_peak > 0.75,
            "breath_phase should crest during exhalation peak; got {phase_at_peak}"
        );
        assert!(
            phase_at_trough < 0.25,
            "breath_phase should settle low at breath trough; got {phase_at_trough}"
        );
    }

    #[test]
    fn breath_envelope_falls_back_gracefully_on_silence_or_loud_erratic_noise() {
        // 1. Quiet room silence -> signal_valid stays false.
        let mut silent_proc = BreathEnvelopeProcessor::new(48_000);
        let mut snap = MicBreathTelemetry::default();
        for _ in 0..200 {
            snap = silent_proc.step_rms(0.001, 0.05);
        }
        assert!(!snap.signal_valid);
        assert!(snap.confidence < 0.15);

        // 2. Loud erratic chatter / clipping bursts -> rejects and falls back gracefully.
        let mut noisy_proc = BreathEnvelopeProcessor::new(48_000);
        for i in 0..240 {
            let burst = if i % 2 == 0 { 0.72 } else { 0.04 };
            snap = noisy_proc.step_rms(burst, 0.05);
        }
        assert!(
            !snap.signal_valid,
            "loud erratic noise must trigger graceful timed fallback (conf={})",
            snap.confidence
        );
    }

    #[test]
    fn mic_stream_never_initializes_when_disabled_and_closes_immediately_on_safeword_or_exit() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyDspPlugin))
            // Use headless no-hardware runtime so test runs deterministically on any CI runner without mic.
            .insert_resource(MicBreathRuntime::new(true));

        // Default config MUST be off-by-default.
        assert!(!app.world().resource::<MicBreathSyncConfig>().enabled);

        // Even during an active session, mic stream NEVER opens when toggle is off.
        app.world_mut()
            .resource_mut::<MicBreathSyncConfig>()
            .session_active = true;
        app.update();
        assert!(!app.world().resource::<MicBreathRuntime>().is_open());
        assert!(!app.world().resource::<MicBreathTelemetry>().stream_open);

        // Explicitly opt in -> opens on demand!
        app.world_mut()
            .resource_mut::<MicBreathSyncConfig>()
            .enabled = true;
        app.update();
        assert!(app.world().resource::<MicBreathRuntime>().is_open());
        assert!(app.world().resource::<MicBreathTelemetry>().stream_open);

        // Session exit (`session_active = false`) -> closes immediately!
        app.world_mut()
            .resource_mut::<MicBreathSyncConfig>()
            .session_active = false;
        app.update();
        assert!(!app.world().resource::<MicBreathRuntime>().is_open());

        // Re-open in active session, then fire hardware Safeword -> closes immediately in PreUpdate!
        app.world_mut()
            .resource_mut::<MicBreathSyncConfig>()
            .session_active = true;
        app.update();
        assert!(app.world().resource::<MicBreathRuntime>().is_open());

        app.world_mut().write_message(EmergencyEjectEvent);
        app.update();
        assert!(
            !app.world().resource::<MicBreathRuntime>().is_open(),
            "Safeword EmergencyEjectEvent must close mic stream immediately"
        );
        assert!(!app.world().resource::<MicBreathTelemetry>().stream_open);
    }

    #[test]
    fn step_rms_matches_push_interleaved_for_scalar_worklet_frames() {
        let sample_rate = 48_000_u32;
        let frames = 2048_usize;
        let samples: Vec<f32> = (0..frames)
            .map(|i| 0.08 * ((i as f32) * 0.05).sin())
            .collect();
        let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / frames as f64).sqrt() as f32;
        let dt = (frames as f32) / (sample_rate as f32);

        let mut proc_interleaved = BreathEnvelopeProcessor::new(sample_rate);
        let mut proc_rms = BreathEnvelopeProcessor::new(sample_rate);

        let a = proc_interleaved.push_interleaved(&samples, 1);
        let b = proc_rms.step_rms(rms, dt);
        assert!((a.breath_phase - b.breath_phase).abs() < 1e-4);
        assert!((a.confidence - b.confidence).abs() < 1e-4);
    }
}
