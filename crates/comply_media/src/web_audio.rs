#![cfg(target_arch = "wasm32")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use js_sys::{Array, Float32Array, Object, Reflect, Uint8Array};
use tracing::{info, warn};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    AudioBuffer, AudioContext, AudioContextOptions, AudioContextState, AudioProcessingEvent,
    AudioWorkletNode, AudioWorkletNodeOptions, Blob, BlobPropertyBag, GainNode,
    ScriptProcessorNode, Url, VisibilityState,
};

use crate::audio_output::AudioOutputProcessor;
use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE};
use crate::memory_audio::{DecodedMemoryAudio, interleave_and_resample_to_48k_stereo};

const WORKLET_PROCESSOR_NAME: &str = "comply-pcm-worklet";
const TARGET_LEAD_SECS: f64 = 0.085;
const MAX_FRAME_RENDER_SAMPLES: usize = 4096 * INTERNAL_CHANNELS;

const WORKLET_JS_SOURCE: &str = r#"
class ComplyPcmWorkletProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.queue = [];
    this.offset = 0;
    this.fadeScale = 1.0;
    this.fadeStep = 0.0;
    this.emergencyMuted = false;

    this.port.onmessage = (event) => {
      const msg = event.data;
      if (!msg || !msg.type) return;
      if (msg.type === "chunk" && msg.samples instanceof Float32Array) {
        if (this.queue.length >= 24) {
          this.queue.shift();
          this.offset = 0;
        }
        this.queue.push(msg.samples);
      } else if (msg.type === "emergencyFade") {
        const ms = Math.max(1, Number(msg.fadeMs) || 150);
        const totalSamples = Math.max(1, (sampleRate * ms) / 1000);
        this.fadeStep = this.fadeScale / totalSamples;
        this.emergencyMuted = true;
      } else if (msg.type === "resetFade") {
        this.emergencyMuted = false;
        this.fadeScale = 1.0;
        this.fadeStep = 0.0;
      } else if (msg.type === "clearQueue") {
        this.queue.length = 0;
        this.offset = 0;
      }
    };
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const outL = out[0];
    const outR = out.length > 1 ? out[1] : null;
    const frames = outL.length;

    for (let i = 0; i < frames; i++) {
      let l = 0.0;
      let r = 0.0;

      while (this.queue.length > 0) {
        const cur = this.queue[0];
        if (this.offset + 1 < cur.length) {
          l = cur[this.offset];
          r = cur[this.offset + 1];
          this.offset += 2;
          break;
        } else {
          this.queue.shift();
          this.offset = 0;
        }
      }

      if (this.emergencyMuted && this.fadeScale > 0.0) {
        this.fadeScale = Math.max(0.0, this.fadeScale - this.fadeStep);
      }

      const g = this.fadeScale;
      outL[i] = l * g;
      if (outR) outR[i] = r * g;
    }

    if (this.emergencyMuted && this.fadeScale <= 0.0) {
      this.queue.length = 0;
      this.offset = 0;
    }

    return true;
  }
}

registerProcessor("comply-pcm-worklet", ComplyPcmWorkletProcessor);
"#;

/// WebAssembly Web Audio API backend pulling stereo 48 kHz buffers from [`AudioOutputProcessor`],
/// unlocking smoothly on the first user interaction and executing `<= 150ms` emergency safety
/// fades inside the AudioWorklet & `GainNode` even if the tab is throttled.
pub struct WebAudioOutputEngine {
    processor: Rc<RefCell<AudioOutputProcessor>>,
    ctx: Option<AudioContext>,
    master_gain: Option<GainNode>,
    worklet: Rc<RefCell<Option<AudioWorkletNode>>>,
    fallback_script_node: Rc<RefCell<Option<ScriptProcessorNode>>>,
    _fallback_closure: Rc<RefCell<Option<Closure<dyn FnMut(AudioProcessingEvent)>>>>,
    init_started: bool,
    emergency_muted: Rc<Cell<bool>>,
    last_audio_time_queued: f64,
    scratch: Vec<f32>,
    _gesture_closures: Vec<Closure<dyn FnMut(web_sys::Event)>>,
}

impl WebAudioOutputEngine {
    pub fn start(processor: AudioOutputProcessor) -> Self {
        let mut engine = Self {
            processor: Rc::new(RefCell::new(processor)),
            ctx: None,
            master_gain: None,
            worklet: Rc::new(RefCell::new(None)),
            fallback_script_node: Rc::new(RefCell::new(None)),
            _fallback_closure: Rc::new(RefCell::new(None)),
            init_started: false,
            emergency_muted: Rc::new(Cell::new(false)),
            last_audio_time_queued: 0.0,
            scratch: vec![0.0_f32; MAX_FRAME_RENDER_SAMPLES],
            _gesture_closures: Vec::new(),
        };

        engine.try_init_context();
        engine.install_user_gesture_unlockers();
        engine
    }

    fn try_init_context(&mut self) {
        if self.init_started {
            return;
        }
        let opts = AudioContextOptions::new();
        opts.set_sample_rate(INTERNAL_SAMPLE_RATE as f32);

        let ctx = match AudioContext::new_with_context_options(&opts)
            .or_else(|_| AudioContext::new())
        {
            Ok(c) => c,
            Err(err) => {
                warn!(target: "comply::media", ?err, "Web AudioContext unavailable; running headless");
                return;
            }
        };

        let gain = match ctx.create_gain() {
            Ok(g) => g,
            Err(err) => {
                warn!(target: "comply::media", ?err, "Failed to create Web Audio GainNode");
                return;
            }
        };
        if let Err(err) = gain.connect_with_audio_node(&ctx.destination()) {
            warn!(target: "comply::media", ?err, "Failed to connect GainNode to AudioDestination");
            return;
        }

        self.init_started = true;
        self.last_audio_time_queued = ctx.current_time();
        self.ctx = Some(ctx.clone());
        self.master_gain = Some(gain.clone());

        self.setup_worklet_or_fallback(ctx, gain);
    }

    fn setup_worklet_or_fallback(&mut self, ctx: AudioContext, gain: GainNode) {
        let Ok(worklet) = ctx.audio_worklet() else {
            self.install_script_processor_fallback(&ctx, &gain);
            return;
        };

        let parts = Array::new();
        parts.push(&JsValue::from_str(WORKLET_JS_SOURCE));
        let bag = BlobPropertyBag::new();
        bag.set_type("application/javascript");
        let Ok(blob) = Blob::new_with_str_sequence_and_options(&parts, &bag) else {
            self.install_script_processor_fallback(&ctx, &gain);
            return;
        };
        let Ok(blob_url) = Url::create_object_url_with_blob(&blob) else {
            self.install_script_processor_fallback(&ctx, &gain);
            return;
        };

        let Ok(promise) = worklet.add_module(&blob_url) else {
            let _ = Url::revoke_object_url(&blob_url);
            self.install_script_processor_fallback(&ctx, &gain);
            return;
        };

        let worklet_slot = Rc::clone(&self.worklet);
        let fallback_slot = Rc::clone(&self.fallback_script_node);
        let fallback_closure = Rc::clone(&self._fallback_closure);
        let processor = Rc::clone(&self.processor);
        let emergency_muted = Rc::clone(&self.emergency_muted);
        let ctx_clone = ctx.clone();
        let gain_clone = gain.clone();

        wasm_bindgen_futures::spawn_local(async move {
            let res = wasm_bindgen_futures::JsFuture::from(promise).await;
            let _ = Url::revoke_object_url(&blob_url);
            if let Err(err) = res {
                warn!(target: "comply::media", ?err, "AudioWorklet registration failed; falling back to ScriptProcessorNode");
                install_script_processor_inner(
                    &ctx_clone,
                    &gain_clone,
                    processor,
                    fallback_slot,
                    fallback_closure,
                );
                return;
            }

            let opts = AudioWorkletNodeOptions::new();
            opts.set_number_of_inputs(0);
            opts.set_number_of_outputs(1);
            let ch_counts = Array::new();
            ch_counts.push(&JsValue::from_f64(INTERNAL_CHANNELS as f64));
            opts.set_output_channel_count(&ch_counts);

            match AudioWorkletNode::new_with_options(&ctx_clone, WORKLET_PROCESSOR_NAME, &opts) {
                Ok(node) => {
                    if let Err(err) = node.connect_with_audio_node(&gain_clone) {
                        warn!(target: "comply::media", ?err, "Failed connecting AudioWorkletNode; using ScriptProcessorNode");
                        install_script_processor_inner(
                            &ctx_clone,
                            &gain_clone,
                            processor,
                            fallback_slot,
                            fallback_closure,
                        );
                        return;
                    }
                    if emergency_muted.get() {
                        post_worklet_cmd(&node, "emergencyFade", Some(1));
                    }
                    *worklet_slot.borrow_mut() = Some(node);
                    info!(
                        target: "comply::media",
                        sample_rate = ctx_clone.sample_rate(),
                        "Started Web AudioWorklet stereo synth & PCM output engine"
                    );
                }
                Err(err) => {
                    warn!(target: "comply::media", ?err, "AudioWorkletNode creation failed; using ScriptProcessorNode");
                    install_script_processor_inner(
                        &ctx_clone,
                        &gain_clone,
                        processor,
                        fallback_slot,
                        fallback_closure,
                    );
                }
            }
        });
    }

    fn install_script_processor_fallback(&mut self, ctx: &AudioContext, gain: &GainNode) {
        install_script_processor_inner(
            ctx,
            gain,
            Rc::clone(&self.processor),
            Rc::clone(&self.fallback_script_node),
            Rc::clone(&self._fallback_closure),
        );
    }

    fn install_user_gesture_unlockers(&mut self) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(ctx) = self.ctx.clone() else {
            return;
        };

        for event_name in ["pointerdown", "keydown"] {
            let ctx_cb = ctx.clone();
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
                if ctx_cb.state() == AudioContextState::Suspended {
                    let _ = ctx_cb.resume();
                }
            });
            let _ =
                window.add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
            self._gesture_closures.push(cb);
        }
    }

    /// Resumes the browser `AudioContext` strictly inside an active user interaction/start gesture.
    pub fn unlock_on_user_gesture(&mut self) {
        self.try_init_context();
        if let Some(ctx) = self.ctx.as_ref()
            && ctx.state() == AudioContextState::Suspended
        {
            let _ = ctx.resume();
        }
    }

    /// Returns the shared Web `AudioContext`, initializing it lazily if needed.
    pub fn audio_context(&mut self) -> Option<AudioContext> {
        self.try_init_context();
        self.ctx.clone()
    }

    /// Returns the shared master safety `GainNode` (connected to `AudioDestination`), initializing lazily.
    pub fn master_gain(&mut self) -> Option<GainNode> {
        self.try_init_context();
        self.master_gain.clone()
    }

    /// Mirrors external stereo PCM frames (e.g. `HtmlVideoElement` audio tap) into `DspAudioTap`.
    pub fn push_external_dsp_tap(&self, interleaved_stereo: &[f32]) {
        if let Ok(mut proc) = self.processor.try_borrow_mut() {
            proc.push_external_dsp_tap_samples(interleaved_stereo);
        }
    }

    /// Decodes user-selected local audio bytes 100% client-side in-browser via Web Audio
    /// `AudioContext.decodeAudioData()`, resampling to 48 kHz stereo `f32` PCM (`FEAT-48`).
    pub fn decode_audio_bytes_async(
        &mut self,
        bytes: Vec<u8>,
        generation: u64,
        autoplay: bool,
        sink: Arc<Mutex<Option<DecodedMemoryAudio>>>,
    ) {
        self.try_init_context();
        let Some(ctx) = self.ctx.clone() else {
            if let Ok(mut guard) = sink.lock() {
                *guard = Some(DecodedMemoryAudio {
                    generation,
                    autoplay,
                    result: Err(
                        "Browser Web AudioContext unavailable for local decoding.".to_string()
                    ),
                });
            }
            return;
        };

        let uint8 = Uint8Array::from(bytes.as_slice());
        let array_buf = uint8.buffer();
        let promise = match ctx.decode_audio_data(&array_buf) {
            Ok(p) => p,
            Err(err) => {
                if let Ok(mut guard) = sink.lock() {
                    *guard = Some(DecodedMemoryAudio {
                        generation,
                        autoplay,
                        result: Err(format!("Browser rejected local audio buffer: {err:?}")),
                    });
                }
                return;
            }
        };

        wasm_bindgen_futures::spawn_local(async move {
            let outcome = match wasm_bindgen_futures::JsFuture::from(promise).await {
                Ok(js_val) => match js_val.dyn_into::<AudioBuffer>() {
                    Ok(audio_buf) => {
                        let frames = audio_buf.length() as usize;
                        let channels = audio_buf.number_of_channels();
                        let sr = audio_buf.sample_rate().round().max(1.0) as u32;
                        if frames == 0 || channels == 0 {
                            Err("Decoded local audio contained zero samples.".to_string())
                        } else {
                            let mut left = vec![0.0_f32; frames];
                            if let Err(err) = audio_buf.copy_from_channel(&mut left, 0) {
                                Err(format!(
                                    "Failed reading channel 0 from AudioBuffer: {err:?}"
                                ))
                            } else if channels >= 2 {
                                let mut right = vec![0.0_f32; frames];
                                if audio_buf.copy_from_channel(&mut right, 1).is_ok() {
                                    Ok(interleave_and_resample_to_48k_stereo(
                                        &left,
                                        Some(&right),
                                        sr,
                                    ))
                                } else {
                                    Ok(interleave_and_resample_to_48k_stereo(&left, None, sr))
                                }
                            } else {
                                Ok(interleave_and_resample_to_48k_stereo(&left, None, sr))
                            }
                        }
                    }
                    Err(err) => Err(format!("Unexpected decodeAudioData result: {err:?}")),
                },
                Err(err) => Err(format!(
                    "Browser could not decode local audio file: {err:?}"
                )),
            };

            if let Ok(mut guard) = sink.lock() {
                *guard = Some(DecodedMemoryAudio {
                    generation,
                    autoplay,
                    result: outcome,
                });
            }
        });
    }

    /// Schedules immediate `<= 150ms` Web Audio attenuation on the audio thread.
    pub fn trigger_emergency_fade(&mut self, fade_ms: u32) {
        self.emergency_muted.set(true);
        if let Some(node) = self.worklet.borrow().as_ref() {
            post_worklet_cmd(node, "emergencyFade", Some(fade_ms));
        }
        if let (Some(ctx), Some(gain)) = (self.ctx.as_ref(), self.master_gain.as_ref()) {
            let now = ctx.current_time();
            let param = gain.gain();
            let _ = param.cancel_scheduled_values(now);
            let _ = param.set_value_at_time(param.value(), now);
            let _ = param.linear_ramp_to_value_at_time(0.0, now + (fade_ms as f64 / 1000.0));
        }
    }

    /// Restores Web Audio output gain when starting a clean session after safety eject clears.
    pub fn clear_emergency_fade(&mut self) {
        if !self.emergency_muted.get() {
            return;
        }
        self.emergency_muted.set(false);
        if let Some(node) = self.worklet.borrow().as_ref() {
            post_worklet_cmd(node, "clearQueue", None);
            post_worklet_cmd(node, "resetFade", None);
        }
        if let (Some(ctx), Some(gain)) = (self.ctx.as_ref(), self.master_gain.as_ref()) {
            let now = ctx.current_time();
            let param = gain.gain();
            let _ = param.cancel_scheduled_values(now);
            let _ = param.set_value_at_time(1.0, now);
            self.last_audio_time_queued = now;
        }
    }

    /// Pumps stereo 48 kHz frames from [`AudioOutputProcessor`] to the AudioWorklet.
    pub fn pump(&mut self) {
        let Some(ctx) = self.ctx.as_ref() else {
            return;
        };
        if ctx.state() != AudioContextState::Running {
            self.last_audio_time_queued = ctx.current_time();
            return;
        }

        // Skip feeding queued worklet chunks while the browser tab is hidden to avoid buildup.
        let hidden = web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| d.visibility_state() == VisibilityState::Hidden);
        if hidden {
            self.last_audio_time_queued = ctx.current_time();
            return;
        }

        let worklet_guard = self.worklet.borrow();
        let Some(node) = worklet_guard.as_ref() else {
            return;
        };

        let now = ctx.current_time();
        if self.last_audio_time_queued < now {
            self.last_audio_time_queued = now;
        }
        let target_time = now + TARGET_LEAD_SECS;
        let lead_needed = (target_time - self.last_audio_time_queued).max(0.0);
        let frames_needed = ((lead_needed * INTERNAL_SAMPLE_RATE as f64).ceil() as usize)
            .min(MAX_FRAME_RENDER_SAMPLES / INTERNAL_CHANNELS);
        if frames_needed < 128 {
            return;
        }

        let sample_count = frames_needed * INTERNAL_CHANNELS;
        {
            let mut proc = self.processor.borrow_mut();
            proc.render_stereo_48k(&mut self.scratch[..sample_count]);
        }

        let js_samples = Float32Array::from(&self.scratch[..sample_count]);
        let msg = Object::new();
        let _ = Reflect::set(
            &msg,
            &JsValue::from_str("type"),
            &JsValue::from_str("chunk"),
        );
        let _ = Reflect::set(&msg, &JsValue::from_str("samples"), &js_samples.into());

        if let Ok(port) = node.port() {
            let _ = port.post_message(&msg);
        }
        self.last_audio_time_queued += frames_needed as f64 / INTERNAL_SAMPLE_RATE as f64;
    }
}

fn post_worklet_cmd(node: &AudioWorkletNode, kind: &str, fade_ms: Option<u32>) {
    let msg = Object::new();
    let _ = Reflect::set(&msg, &JsValue::from_str("type"), &JsValue::from_str(kind));
    if let Some(ms) = fade_ms {
        let _ = Reflect::set(
            &msg,
            &JsValue::from_str("fadeMs"),
            &JsValue::from_f64(ms as f64),
        );
    }
    if let Ok(port) = node.port() {
        let _ = port.post_message(&msg);
    }
}

fn install_script_processor_inner(
    ctx: &AudioContext,
    gain: &GainNode,
    processor: Rc<RefCell<AudioOutputProcessor>>,
    node_slot: Rc<RefCell<Option<ScriptProcessorNode>>>,
    closure_slot: Rc<RefCell<Option<Closure<dyn FnMut(AudioProcessingEvent)>>>>,
) {
    if node_slot.borrow().is_some() {
        return;
    }
    let Ok(sp) = ctx
        .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(
            1024,
            0,
            INTERNAL_CHANNELS as u32,
        )
    else {
        return;
    };

    let mut scratch = vec![0.0_f32; 1024 * INTERNAL_CHANNELS];
    let mut mono_l = vec![0.0_f32; 1024];
    let mut mono_r = vec![0.0_f32; 1024];

    let cb = Closure::<dyn FnMut(AudioProcessingEvent)>::new(move |ev: AudioProcessingEvent| {
        let Ok(out_buf) = ev.output_buffer() else {
            return;
        };
        let frames = out_buf.length() as usize;
        if scratch.len() < frames * INTERNAL_CHANNELS {
            scratch.resize(frames * INTERNAL_CHANNELS, 0.0);
            mono_l.resize(frames, 0.0);
            mono_r.resize(frames, 0.0);
        }
        {
            let mut proc = processor.borrow_mut();
            proc.render_stereo_48k(&mut scratch[..frames * INTERNAL_CHANNELS]);
        }
        for i in 0..frames {
            mono_l[i] = scratch[i * 2];
            mono_r[i] = scratch[i * 2 + 1];
        }
        let _ = out_buf.copy_to_channel(&mono_l[..frames], 0);
        if out_buf.number_of_channels() > 1 {
            let _ = out_buf.copy_to_channel(&mono_r[..frames], 1);
        }
    });

    sp.set_onaudioprocess(Some(cb.as_ref().unchecked_ref()));
    let _ = sp.connect_with_audio_node(gain);
    *closure_slot.borrow_mut() = Some(cb);
    *node_slot.borrow_mut() = Some(sp);
    info!(target: "comply::media", "Started Web ScriptProcessorNode audio fallback");
}
