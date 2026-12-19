use bevy::ecs::resource::Resource;

/// Shared frame metadata & 16x16 border sample produced by `WebVideoEngine` (`FEAT-49`)
/// and consumed by `comply_visuals` on both `wasm32` and native tests.
#[derive(Resource, Debug, Clone, Default)]
pub struct WebVideoFrameState {
    pub active: bool,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub frame_counter: u64,
    pub border_rgba_16x16: Option<Vec<u8>>,
    pub border_seq: u64,
}

impl WebVideoFrameState {
    pub fn reset(&mut self) {
        self.active = false;
        self.width = 0;
        self.height = 0;
        self.border_rgba_16x16 = None;
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::RefCell;

    use tracing::{info, warn};
    use wasm_bindgen::JsCast;
    use web_sys::{
        AnalyserNode, BiquadFilterNode, BiquadFilterType, CanvasRenderingContext2d, GainNode,
        HtmlCanvasElement, HtmlElement, HtmlMediaElement, HtmlVideoElement, MediaElementAudioSourceNode,
        Url,
    };
    use web_time::{Duration, Instant};

    use super::WebVideoFrameState;
    use crate::audio_output::AudioCallbackControl;
    use crate::clock::{MediaClock, PlaybackState};
    use crate::web_audio::WebAudioOutputEngine;

    const BORDER_SAMPLE_DIM: u32 = 16;
    const BORDER_SAMPLE_MIN_INTERVAL: Duration = Duration::from_millis(67); // <= 15 Hz readback cap
    const ANALYSER_FFT_SIZE: usize = 1024;

    thread_local! {
        static ACTIVE_WEB_VIDEO_EL: RefCell<Option<HtmlVideoElement>> = const { RefCell::new(None) };
    }

    /// Returns the currently active `HtmlVideoElement` for direct `RenderApp` GPU texture upload.
    pub fn current_web_video_element() -> Option<HtmlVideoElement> {
        ACTIVE_WEB_VIDEO_EL.with(|slot| slot.borrow().clone())
    }

    fn set_active_web_video_element(el: Option<HtmlVideoElement>) {
        ACTIVE_WEB_VIDEO_EL.with(|slot| {
            *slot.borrow_mut() = el;
        });
    }

    /// Browser hardware-accelerated local video engine (`HtmlVideoElement` + Web Audio graph).
    pub struct WebVideoEngine {
        video: Option<HtmlVideoElement>,
        media_source: Option<MediaElementAudioSourceNode>,
        muffle_filter: Option<BiquadFilterNode>,
        video_gain: Option<GainNode>,
        analyser: Option<AnalyserNode>,
        audio_graph_wired: bool,
        border_canvas: Option<HtmlCanvasElement>,
        border_ctx: Option<CanvasRenderingContext2d>,
        active_object_url: Option<String>,
        active: bool,
        desired_playing: bool,
        generation: u64,
        ended_reported: bool,
        last_video_time: f64,
        last_border_sample: Instant,
        mono_scratch: Vec<f32>,
        stereo_scratch: Vec<f32>,
    }

    impl Default for WebVideoEngine {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WebVideoEngine {
        pub fn new() -> Self {
            Self {
                video: None,
                media_source: None,
                muffle_filter: None,
                video_gain: None,
                analyser: None,
                audio_graph_wired: false,
                border_canvas: None,
                border_ctx: None,
                active_object_url: None,
                active: false,
                desired_playing: false,
                generation: 0,
                ended_reported: false,
                last_video_time: -1.0,
                last_border_sample: Instant::now() - BORDER_SAMPLE_MIN_INTERVAL,
                mono_scratch: vec![0.0_f32; ANALYSER_FFT_SIZE],
                stereo_scratch: vec![0.0_f32; ANALYSER_FFT_SIZE * 2],
            }
        }

        pub fn is_active(&self) -> bool {
            self.active
        }

        fn ensure_elements(&mut self, web_audio: &mut WebAudioOutputEngine) -> Result<(), String> {
            if self.video.is_none() {
                let doc = web_sys::window()
                    .and_then(|w| w.document())
                    .ok_or_else(|| "Browser DOM document unavailable".to_string())?;
                let el = doc
                    .create_element("video")
                    .map_err(|e| format!("Failed creating <video> element: {e:?}"))?;
                let _ = el.set_attribute("playsinline", "");
                let _ = el.set_attribute("webkit-playsinline", "");
                if let Ok(html_el) = el.clone().dyn_into::<HtmlElement>() {
                    let _ = html_el.style().set_property("display", "none");
                }
                let video = el
                    .dyn_into::<HtmlVideoElement>()
                    .map_err(|_| "Created element is not HTMLVideoElement".to_string())?;
                video.set_preload("auto");
                video.set_muted(false);
                video.set_loop(false);
                self.video = Some(video);
            }

            if self.border_canvas.is_none()
                && let Some(doc) = web_sys::window().and_then(|w| w.document())
                && let Ok(canvas_el) = doc.create_element("canvas")
                && let Ok(canvas) = canvas_el.dyn_into::<HtmlCanvasElement>()
            {
                canvas.set_width(BORDER_SAMPLE_DIM);
                canvas.set_height(BORDER_SAMPLE_DIM);
                if let Ok(Some(ctx_obj)) = canvas.get_context("2d")
                    && let Ok(ctx) = ctx_obj.dyn_into::<CanvasRenderingContext2d>()
                {
                    self.border_ctx = Some(ctx);
                }
                self.border_canvas = Some(canvas);
            }

            if !self.audio_graph_wired
                && let (Some(video), Some(ctx), Some(master_gain)) = (
                    self.video.as_ref(),
                    web_audio.audio_context(),
                    web_audio.master_gain(),
                )
            {
                let media_el: &HtmlMediaElement = video.as_ref();
                match ctx.create_media_element_source(media_el) {
                    Ok(source) => {
                        let filter = ctx
                            .create_biquad_filter()
                            .map_err(|e| format!("Failed creating BiquadFilterNode: {e:?}"))?;
                        filter.set_type(BiquadFilterType::Lowpass);
                        filter.frequency().set_value(18_000.0);
                        filter.q().set_value(0.707);

                        let gain = ctx
                            .create_gain()
                            .map_err(|e| format!("Failed creating video GainNode: {e:?}"))?;
                        gain.gain().set_value(1.0);

                        let analyser = ctx
                            .create_analyser()
                            .map_err(|e| format!("Failed creating AnalyserNode: {e:?}"))?;
                        analyser.set_fft_size(ANALYSER_FFT_SIZE as u32);

                        let _ = source.connect_with_audio_node(&filter);
                        let _ = filter.connect_with_audio_node(&gain);
                        let _ = gain.connect_with_audio_node(&master_gain);
                        let _ = source.connect_with_audio_node(&analyser);

                        self.media_source = Some(source);
                        self.muffle_filter = Some(filter);
                        self.video_gain = Some(gain);
                        self.analyser = Some(analyser);
                        self.audio_graph_wired = true;
                        info!(
                            target: "comply::media",
                            "Wired HtmlVideoElement Web Audio route (BiquadFilter + GainNode + AnalyserNode)"
                        );
                    }
                    Err(err) => {
                        warn!(
                            target: "comply::media",
                            ?err,
                            "createMediaElementSource failed; continuing with native video element audio"
                        );
                    }
                }
            }

            Ok(())
        }

        pub fn load(
            &mut self,
            object_url: String,
            autoplay: bool,
            generation: u64,
            clock: &MediaClock,
            web_audio: &mut WebAudioOutputEngine,
            frame_state: &mut WebVideoFrameState,
        ) {
            self.stop_and_revoke(0, false, clock, frame_state);
            web_audio.unlock_on_user_gesture();

            if let Err(err) = self.ensure_elements(web_audio) {
                warn!(target: "comply::media", error = %err, "WebVideoEngine init failed");
                let _ = Url::revoke_object_url(&object_url);
                clock.set_state(PlaybackState::Error);
                return;
            }

            let Some(video) = self.video.as_ref() else {
                let _ = Url::revoke_object_url(&object_url);
                clock.set_state(PlaybackState::Error);
                return;
            };

            if let (Some(ctx), Some(gain)) = (web_audio.audio_context(), self.video_gain.as_ref()) {
                let now = ctx.current_time();
                let p = gain.gain();
                let _ = p.cancel_scheduled_values(now);
                let _ = p.set_value_at_time(clock.effective_target_gain(), now);
            }
            if let Some(filter) = self.muffle_filter.as_ref() {
                filter.frequency().set_value(18_000.0);
            }

            video.set_src(&object_url);
            video.load();
            set_active_web_video_element(Some(video.clone()));

            self.active_object_url = Some(object_url);
            self.active = true;
            self.desired_playing = autoplay;
            self.generation = generation;
            self.ended_reported = false;
            self.last_video_time = -1.0;

            frame_state.active = true;
            frame_state.generation = generation;
            frame_state.width = 0;
            frame_state.height = 0;
            frame_state.border_rgba_16x16 = None;

            clock.set_position_secs(0.0);
            clock.set_duration_secs(None);
            clock.set_decoder_eof(false);
            clock.set_state(PlaybackState::Loading);

            if autoplay {
                let _ = video.play();
            }
            info!(
                target: "comply::media",
                generation,
                autoplay,
                "Loaded local HtmlVideoElement ObjectURL"
            );
        }

        pub fn play(&mut self, clock: &MediaClock, web_audio: &mut WebAudioOutputEngine) {
            if !self.active {
                return;
            }
            web_audio.unlock_on_user_gesture();
            self.desired_playing = true;
            if let Some(video) = self.video.as_ref() {
                let _ = video.play();
            }
            clock.set_state(PlaybackState::Playing);
        }

        pub fn pause(&mut self, clock: &MediaClock) {
            if !self.active {
                return;
            }
            self.desired_playing = false;
            if let Some(video) = self.video.as_ref() {
                let _ = video.pause();
            }
            clock.set_state(PlaybackState::Paused);
        }

        pub fn seek_secs(&mut self, target_secs: f64, clock: &MediaClock) {
            if !self.active {
                return;
            }
            let clamped = if target_secs.is_finite() {
                target_secs.max(0.0)
            } else {
                0.0
            };
            if let Some(video) = self.video.as_ref() {
                video.set_current_time(clamped);
            }
            self.ended_reported = false;
            self.last_video_time = -1.0;
            clock.set_decoder_eof(false);
            clock.set_position_secs(clamped);
        }

        pub fn stop_and_revoke(
            &mut self,
            fade_ms: u32,
            is_emergency: bool,
            clock: &MediaClock,
            frame_state: &mut WebVideoFrameState,
        ) {
            if let Some(gain) = self.video_gain.as_ref() {
                let param = gain.gain();
                if fade_ms == 0 {
                    param.set_value(0.0);
                } else if let Some(ctx) = self.muffle_filter.as_ref().map(|n| n.context()) {
                    let now = ctx.current_time();
                    let secs = (fade_ms.min(150) as f64) / 1000.0;
                    let _ = param.cancel_scheduled_values(now);
                    let _ = param.set_value_at_time(param.value(), now);
                    let _ = param.linear_ramp_to_value_at_time(0.0, now + secs);
                } else {
                    param.set_value(0.0);
                }
            }

            if let Some(video) = self.video.as_ref() {
                let _ = video.pause();
                let _ = video.remove_attribute("src");
                video.load();
            }

            if let Some(url) = self.active_object_url.take() {
                let _ = Url::revoke_object_url(&url);
                info!(target: "comply::media", "Revoked local browser video ObjectURL");
            }

            set_active_web_video_element(None);
            self.active = false;
            self.desired_playing = false;
            self.ended_reported = false;
            self.last_video_time = -1.0;
            frame_state.reset();

            if is_emergency {
                clock.set_state(PlaybackState::Stopped);
            }
        }

        pub fn tick(
            &mut self,
            clock: &MediaClock,
            control: &AudioCallbackControl,
            web_audio: &mut WebAudioOutputEngine,
            frame_state: &mut WebVideoFrameState,
        ) -> Option<String> {
            if !self.active || self.generation != clock.generation() {
                return None;
            }
            let Some(video) = self.video.as_ref() else {
                return None;
            };

            if let Some(media_err) = video.error() {
                let code = media_err.code();
                let msg = format!(
                    "Browser video playback error (code {code}; codec or container may not be supported by this browser)."
                );
                self.stop_and_revoke(0, false, clock, frame_state);
                clock.set_state(PlaybackState::Error);
                return Some(msg);
            }

            let dur = video.duration();
            if dur.is_finite() && dur > 0.0 {
                clock.set_duration_secs(Some(dur));
            }
            let cur = video.current_time();
            if cur.is_finite() && cur >= 0.0 {
                clock.set_position_secs(cur);
            }

            if let Some(filter) = self.muffle_filter.as_ref() {
                let cutoff = control.muffle_cutoff_hz();
                if (filter.frequency().value() - cutoff).abs() > 5.0 {
                    filter.frequency().set_value(cutoff);
                }
            }
            if let Some(gain) = self.video_gain.as_ref() {
                let target_gain = clock.effective_target_gain() * control.comfort_duck_gain();
                if (gain.gain().value() - target_gain).abs() > 1e-3 {
                    gain.gain().set_value(target_gain);
                }
            }

            if video.ended() {
                if !self.ended_reported {
                    self.ended_reported = true;
                    self.desired_playing = false;
                    clock.set_decoder_eof(true);
                    clock.set_state(PlaybackState::Ended);
                }
                return None;
            }

            if video.ready_state() >= 2 {
                if self.desired_playing && video.paused() {
                    let _ = video.play();
                }

                if video.paused() {
                    if self.desired_playing {
                        clock.set_state(PlaybackState::Loading);
                    } else {
                        clock.set_state(PlaybackState::Paused);
                    }
                } else {
                    clock.set_state(PlaybackState::Playing);
                }

                let vw = video.video_width();
                let vh = video.video_height();
                if vw >= 2 && vh >= 2 {
                    let time_changed = (cur - self.last_video_time).abs() > 1e-4;
                    let size_changed = frame_state.width != vw || frame_state.height != vh;
                    if time_changed || size_changed || frame_state.frame_counter == 0 {
                        self.last_video_time = cur;
                        frame_state.width = vw;
                        frame_state.height = vh;
                        frame_state.frame_counter = frame_state.frame_counter.wrapping_add(1);
                    }

                    let now = Instant::now();
                    if now.duration_since(self.last_border_sample) >= BORDER_SAMPLE_MIN_INTERVAL
                        && let Some(ctx) = self.border_ctx.as_ref()
                        && ctx
                            .draw_image_with_html_video_element_and_dw_and_dh(
                                video,
                                0.0,
                                0.0,
                                BORDER_SAMPLE_DIM as f64,
                                BORDER_SAMPLE_DIM as f64,
                            )
                            .is_ok()
                        && let Ok(img_data) = ctx.get_image_data(
                            0.0,
                            0.0,
                            BORDER_SAMPLE_DIM as f64,
                            BORDER_SAMPLE_DIM as f64,
                        )
                    {
                        self.last_border_sample = now;
                        frame_state.border_rgba_16x16 = Some(img_data.data().0);
                        frame_state.border_seq = frame_state.border_seq.wrapping_add(1);
                    }
                }

                if !video.paused()
                    && let Some(analyser) = self.analyser.as_ref()
                {
                    analyser.get_float_time_domain_data(&mut self.mono_scratch);
                    for (i, &s) in self.mono_scratch.iter().enumerate() {
                        let clean = if s.is_finite() { s } else { 0.0 };
                        self.stereo_scratch[i * 2] = clean;
                        self.stereo_scratch[i * 2 + 1] = clean;
                    }
                    web_audio.push_external_dsp_tap(&self.stereo_scratch);
                }
            }

            None
        }
    }

    impl Drop for WebVideoEngine {
        fn drop(&mut self) {
            if let Some(video) = self.video.as_ref() {
                let _ = video.pause();
                let _ = video.remove_attribute("src");
            }
            if let Some(url) = self.active_object_url.take() {
                let _ = Url::revoke_object_url(&url);
            }
            set_active_web_video_element(None);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use imp::{WebVideoEngine, current_web_video_element};
