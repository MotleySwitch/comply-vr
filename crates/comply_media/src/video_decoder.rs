#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufReader, Read};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Child, ChildStdout, Command, Stdio};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use ringbuf::HeapRb;
#[cfg(not(target_arch = "wasm32"))]
use ringbuf::traits::{Producer, Split};
#[cfg(not(target_arch = "wasm32"))]
use tracing::{error, info, warn};

use crate::audio_output::AudioCallbackControl;
#[cfg(not(target_arch = "wasm32"))]
use crate::audio_output::PLAY_FADE_IN_MS;
#[cfg(not(target_arch = "wasm32"))]
use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, PlaybackState};
use crate::clock::MediaClock;
#[cfg(not(target_arch = "wasm32"))]
use crate::decoder::PCM_RING_CAPACITY_SAMPLES;
use crate::video_frame::BoundedVideoFrameQueue;
#[cfg(not(target_arch = "wasm32"))]
use crate::video_frame::{Nv12Frame, VideoColorRange};

/// Selects which video decoding backend should be preferred for container/video playback (`FEAT-51`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VideoBackendPreference {
    /// Automatically picks compiled `ffmpeg-next` -> native Windows Media Foundation -> `ffmpeg` CLI fallback.
    #[default]
    Auto,
    /// Forces native Windows Media Foundation (`IMFSourceReader`, zero external FFmpeg binaries).
    WindowsMf,
    /// Forces linked `ffmpeg-next` library (requires `--features video-ffmpeg`).
    Ffmpeg,
    /// Forces external `ffmpeg` / `ffprobe` subprocess pipes.
    FfmpegCli,
}

impl VideoBackendPreference {
    /// Human-readable short label for logs and UI status.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::WindowsMf => "Windows Media Foundation",
            Self::Ffmpeg => "FFmpeg (Linked)",
            Self::FfmpegCli => "FFmpeg CLI",
        }
    }
}

/// Returns a concise summary of the compiled/preferred video decoding backend(s) on this platform.
pub fn active_video_backend_summary(preference: VideoBackendPreference) -> &'static str {
    if cfg!(target_arch = "wasm32") {
        return "Browser HtmlVideoElement (Hardware GPU)";
    }
    match preference {
        VideoBackendPreference::Auto => {
            if cfg!(feature = "video-ffmpeg") {
                "Auto (FFmpeg linked -> CLI)"
            } else if cfg!(all(target_os = "windows", feature = "video-windows-mf")) {
                "Auto (Windows Media Foundation -> FFmpeg CLI fallback)"
            } else {
                "Auto (FFmpeg CLI)"
            }
        }
        VideoBackendPreference::WindowsMf => {
            if cfg!(all(target_os = "windows", feature = "video-windows-mf")) {
                "Windows Media Foundation"
            } else {
                "Windows Media Foundation (Unavailable on this target/build)"
            }
        }
        VideoBackendPreference::Ffmpeg => {
            if cfg!(feature = "video-ffmpeg") {
                "FFmpeg (Linked)"
            } else {
                "FFmpeg (Not compiled; enable --features video-ffmpeg)"
            }
        }
        VideoBackendPreference::FfmpegCli => "FFmpeg CLI",
    }
}

/// Commands dispatched from Bevy systems to the background video+audio demuxer thread.
#[derive(Debug, Clone)]
pub enum VideoDecoderCommand {
    Load {
        path: PathBuf,
        autoplay: bool,
        generation: u64,
    },
    Seek {
        target_secs: f64,
        generation: u64,
    },
    Stop {
        generation: u64,
    },
    Shutdown,
}

/// Thread handle and command sender for the off-thread video+audio decoder (`MF` / `FFmpeg` / `CLI`).
pub struct VideoDecoderWorker {
    #[cfg(not(target_arch = "wasm32"))]
    tx: mpsc::Sender<VideoDecoderCommand>,
    #[cfg(not(target_arch = "wasm32"))]
    shutdown: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    active_backend: Arc<Mutex<Option<String>>>,
    #[cfg(not(target_arch = "wasm32"))]
    join_handle: Option<JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    clock: MediaClock,
    #[cfg(target_arch = "wasm32")]
    video_queue: BoundedVideoFrameQueue,
}

impl VideoDecoderWorker {
    pub fn spawn(
        video_queue: BoundedVideoFrameQueue,
        clock: MediaClock,
        control: Arc<AudioCallbackControl>,
    ) -> Self {
        Self::spawn_with_backend(
            video_queue,
            clock,
            control,
            VideoBackendPreference::Auto,
        )
    }

    pub fn spawn_with_backend(
        video_queue: BoundedVideoFrameQueue,
        clock: MediaClock,
        control: Arc<AudioCallbackControl>,
        preference: VideoBackendPreference,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = mpsc::channel::<VideoDecoderCommand>();
            let shutdown = Arc::new(AtomicBool::new(false));
            let last_error = Arc::new(Mutex::new(None));
            let active_backend = Arc::new(Mutex::new(None));

            let worker_shutdown = Arc::clone(&shutdown);
            let worker_error = Arc::clone(&last_error);
            let worker_backend = Arc::clone(&active_backend);

            let join_handle = thread::Builder::new()
                .name("comply-video-decoder".into())
                .spawn(move || {
                    video_decoder_loop(
                        rx,
                        video_queue,
                        clock,
                        control,
                        worker_shutdown,
                        worker_error,
                        worker_backend,
                        preference,
                    );
                })
                .ok();

            Self {
                tx,
                shutdown,
                last_error,
                active_backend,
                join_handle,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (control, preference);
            Self {
                last_error: Arc::new(Mutex::new(None)),
                active_backend: Arc::new(Mutex::new(None)),
                clock,
                video_queue,
            }
        }
    }

    pub fn send(&self, cmd: VideoDecoderCommand) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.tx.send(cmd);
        }
        #[cfg(target_arch = "wasm32")]
        {
            match cmd {
                VideoDecoderCommand::Load { generation, .. }
                    if generation == self.clock.generation() =>
                {
                    self.clock.set_state(crate::clock::PlaybackState::Error);
                    if let Ok(mut g) = self.last_error.lock() {
                        *g = Some(
                            "Web Open-Ended Mode active: local video playback is added in FEAT-49."
                                .to_string(),
                        );
                    }
                }
                VideoDecoderCommand::Stop { generation } if generation == self.clock.generation() => {
                    self.video_queue.flush();
                    self.clock.set_decoder_eof(false);
                }
                _ => {}
            }
        }
    }

    pub fn take_last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|mut g| g.take())
    }

    pub fn active_backend_name(&self) -> Option<String> {
        self.active_backend.lock().ok().and_then(|g| g.clone())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for VideoDecoderWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.tx.send(VideoDecoderCommand::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn video_decoder_loop(
    rx: mpsc::Receiver<VideoDecoderCommand>,
    video_queue: BoundedVideoFrameQueue,
    clock: MediaClock,
    control: Arc<AudioCallbackControl>,
    shutdown: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    active_backend: Arc<Mutex<Option<String>>>,
    preference: VideoBackendPreference,
) {
    #[cfg(feature = "video-ffmpeg")]
    let ffmpeg_init_err = ffmpeg_backend::ensure_ffmpeg_init().err();
    #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
    let mf_guard = crate::video_mf::MfRuntimeGuard::init();

    let ffmpeg_bin = cli_backend::resolve_tool_binary("ffmpeg");
    let ffprobe_bin = cli_backend::resolve_tool_binary("ffprobe");

    enum ActiveVideoSession {
        #[cfg(feature = "video-ffmpeg")]
        Ffmpeg(Box<ffmpeg_backend::ActiveFfmpegMedia>),
        #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
        WindowsMf(Box<crate::video_mf::MfVideoSession>),
        Cli(Box<cli_backend::ActiveCliVideo>),
    }

    impl ActiveVideoSession {
        fn is_eof(&self) -> bool {
            match self {
                #[cfg(feature = "video-ffmpeg")]
                Self::Ffmpeg(s) => s.eof,
                #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
                Self::WindowsMf(s) => s.is_fully_eof(),
                Self::Cli(s) => s.video_eof,
            }
        }

        fn generation(&self) -> u64 {
            match self {
                #[cfg(feature = "video-ffmpeg")]
                Self::Ffmpeg(s) => s.generation,
                #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
                Self::WindowsMf(s) => s.generation(),
                Self::Cli(s) => s.generation,
            }
        }

        fn should_stop_for(&self, generation: u64, clock: &MediaClock) -> bool {
            let g = self.generation();
            g <= generation || g != clock.generation()
        }
    }

    let set_backend_label = |label: Option<&str>| {
        if let Ok(mut guard) = active_backend.lock() {
            *guard = label.map(ToOwned::to_owned);
        }
    };

    let open_session = |path: &Path, generation: u64| -> Result<(ActiveVideoSession, &'static str), String> {
        let try_ffmpeg = || -> Result<(ActiveVideoSession, &'static str), String> {
            #[cfg(feature = "video-ffmpeg")]
            {
                if let Some(init_err) = ffmpeg_init_err.as_deref() {
                    return Err(init_err.to_string());
                }
                let s = ffmpeg_backend::open_ffmpeg_video(
                    path,
                    generation,
                    &clock,
                    &control,
                    &video_queue,
                )?;
                Ok((ActiveVideoSession::Ffmpeg(Box::new(s)), "FFmpeg (Linked)"))
            }
            #[cfg(not(feature = "video-ffmpeg"))]
            {
                let _ = (path, generation);
                Err(
                    "Linked FFmpeg backend was not compiled in (rebuild with `--features video-ffmpeg`)."
                        .to_string(),
                )
            }
        };

        let try_windows_mf = || -> Result<(ActiveVideoSession, &'static str), String> {
            #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
            {
                if let Err(ref init_err) = mf_guard {
                    return Err(format!("Windows Media Foundation unavailable: {init_err}"));
                }
                let s = crate::video_mf::MfVideoSession::open(
                    path,
                    generation,
                    &clock,
                    &control,
                    &video_queue,
                )?;
                Ok((
                    ActiveVideoSession::WindowsMf(Box::new(s)),
                    "Windows Media Foundation",
                ))
            }
            #[cfg(not(all(target_os = "windows", feature = "video-windows-mf")))]
            {
                let _ = (path, generation);
                Err(
                    "Windows Media Foundation is only available on Windows builds with `video-windows-mf`."
                        .to_string(),
                )
            }
        };

        let try_cli = || -> Result<(ActiveVideoSession, &'static str), String> {
            let info = cli_backend::probe_video(&ffprobe_bin, path)?;
            if generation != clock.generation() {
                return Err("Load superseded before ffmpeg spawn".to_string());
            }
            let s = cli_backend::spawn_cli_session(
                &ffmpeg_bin,
                path,
                info,
                0.0,
                generation,
                &clock,
                &control,
                &video_queue,
                &shutdown,
            )?;
            Ok((ActiveVideoSession::Cli(Box::new(s)), "FFmpeg CLI"))
        };

        match preference {
            VideoBackendPreference::WindowsMf => try_windows_mf(),
            VideoBackendPreference::Ffmpeg => try_ffmpeg(),
            VideoBackendPreference::FfmpegCli => try_cli(),
            VideoBackendPreference::Auto => {
                #[cfg(feature = "video-ffmpeg")]
                {
                    if let Ok(ok) = try_ffmpeg() {
                        return Ok(ok);
                    }
                }

                #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
                {
                    match try_windows_mf() {
                        Ok(ok) => return Ok(ok),
                        Err(mf_err) => {
                            if generation != clock.generation() {
                                return Err(mf_err);
                            }
                            if cli_backend::has_cli_tools(&ffprobe_bin, &ffmpeg_bin) {
                                warn!(
                                    target: "comply::media",
                                    path = %path.display(),
                                    mf_error = %mf_err,
                                    "Windows Media Foundation could not decode container; falling back to local FFmpeg CLI"
                                );
                                return try_cli().map_err(|cli_err| {
                                    format!("{mf_err} (FFmpeg CLI fallback also failed: {cli_err})")
                                });
                            }
                            return Err(format!(
                                "{mf_err} Install the appropriate Windows video codec extension (e.g. HEVC/VP9/AV1) or place `ffmpeg.exe`/`ffprobe.exe` on PATH."
                            ));
                        }
                    }
                }

                #[cfg(not(all(target_os = "windows", feature = "video-windows-mf")))]
                try_cli()
            }
        }
    };

    let mut active: Option<ActiveVideoSession> = None;

    loop {
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        let cmd = if active.as_ref().is_none_or(|a| a.is_eof()) {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        };

        if let Some(command) = cmd {
            match command {
                VideoDecoderCommand::Shutdown => break,
                VideoDecoderCommand::Stop { generation } => {
                    if active
                        .as_ref()
                        .is_some_and(|a| a.should_stop_for(generation, &clock))
                    {
                        active = None;
                        set_backend_label(None);
                    }
                    if generation == clock.generation() {
                        video_queue.flush();
                        clock.set_decoder_eof(false);
                    }
                    continue;
                }
                VideoDecoderCommand::Load {
                    path,
                    autoplay,
                    generation,
                } => {
                    if generation != clock.generation() {
                        continue;
                    }
                    drop(active.take());
                    set_backend_label(None);
                    clock.set_state(PlaybackState::Loading);

                    match open_session(&path, generation) {
                        Ok((session, backend_name)) => {
                            if generation != clock.generation() {
                                drop(session);
                                continue;
                            }
                            active = Some(session);
                            set_backend_label(Some(backend_name));
                            let started = if autoplay || control.is_play_requested() {
                                control.request_play_if_not_paused_or_emergency(PLAY_FADE_IN_MS)
                            } else {
                                false
                            };
                            if !started && clock.state() == PlaybackState::Loading {
                                clock.set_state(PlaybackState::Paused);
                            }
                        }
                        Err(err) => {
                            if generation != clock.generation() {
                                continue;
                            }
                            error!(target: "comply::media", error = %err, "Video load failed");
                            active = None;
                            set_backend_label(None);
                            video_queue.flush();
                            clock.set_state(PlaybackState::Error);
                            if let Ok(mut guard) = last_error.lock() {
                                *guard = Some(err);
                            }
                        }
                    }
                    continue;
                }
                VideoDecoderCommand::Seek {
                    target_secs,
                    generation,
                } => {
                    if generation != clock.generation() {
                        continue;
                    }
                    match active.take() {
                        None => continue,
                        #[cfg(feature = "video-ffmpeg")]
                        Some(ActiveVideoSession::Ffmpeg(mut media)) => {
                            if let Err(err) = ffmpeg_backend::seek_ffmpeg(
                                &mut media,
                                target_secs,
                                generation,
                                &clock,
                                &control,
                                &video_queue,
                            ) {
                                warn!(target: "comply::media", error = %err, "FFmpeg seek failed");
                            }
                            active = Some(ActiveVideoSession::Ffmpeg(media));
                        }
                        #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
                        Some(ActiveVideoSession::WindowsMf(mut media)) => {
                            if let Err(err) = media.seek(
                                target_secs,
                                generation,
                                &clock,
                                &control,
                                &video_queue,
                            ) {
                                warn!(target: "comply::media", error = %err, "Media Foundation seek failed");
                            }
                            active = Some(ActiveVideoSession::WindowsMf(media));
                        }
                        Some(ActiveVideoSession::Cli(prev)) => {
                            let path = prev.path.clone();
                            let info = prev.info.clone();
                            drop(prev);
                            let clamped = target_secs.max(0.0);
                            match cli_backend::spawn_cli_session(
                                &ffmpeg_bin,
                                &path,
                                info,
                                clamped,
                                generation,
                                &clock,
                                &control,
                                &video_queue,
                                &shutdown,
                            ) {
                                Ok(session) => {
                                    active = Some(ActiveVideoSession::Cli(Box::new(session)));
                                }
                                Err(err) => {
                                    warn!(target: "comply::media", error = %err, "Video seek failed");
                                    active = None;
                                    set_backend_label(None);
                                }
                            }
                        }
                    }
                    continue;
                }
            }
        }

        match active.as_mut() {
            None => continue,
            #[cfg(feature = "video-ffmpeg")]
            Some(ActiveVideoSession::Ffmpeg(media)) => {
                ffmpeg_backend::step_ffmpeg(media, &clock, &video_queue, &shutdown);
            }
            #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
            Some(ActiveVideoSession::WindowsMf(media)) => {
                let _still_active = media.step(&clock, &video_queue);
            }
            Some(ActiveVideoSession::Cli(media)) => {
                cli_backend::step_cli(media, &clock, &video_queue, &shutdown);
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "video-ffmpeg"))]
mod ffmpeg_backend {
    use std::collections::VecDeque;

    use ringbuf::traits::Observer;

    use super::*;
    use crate::resampler::StereoResampler;
    use ffmpeg_next as ffmpeg;
    use ffmpeg_next::format::Pixel;
    use ffmpeg_next::media::Type as MediaType;
    use ffmpeg_next::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
    use ffmpeg_next::util::frame::{Audio as AudioFrame, Video as VideoFrame};

    pub(super) struct ActiveFfmpegMedia {
        ictx: ffmpeg::format::context::Input,
        video_stream_idx: usize,
        video_time_base: f64,
        video_decoder: ffmpeg::decoder::Video,
        scaler: ScaleContext,
        audio_stream_idx: Option<usize>,
        audio_decoder: Option<ffmpeg::decoder::Audio>,
        audio_resampler: StereoResampler,
        audio_scratch: Vec<f32>,
        pcm_producer: ringbuf::HeapProd<f32>,
        pending_video: VecDeque<Nv12Frame>,
        silent_frames_pushed: u64,
        color_range: VideoColorRange,
        pub(super) generation: u64,
        pub(super) eof: bool,
    }

    pub(super) fn ensure_ffmpeg_init() -> Result<(), String> {
        ffmpeg::init().map_err(|err| format!("FFmpeg init failed: {err}"))
    }

    pub(super) fn open_ffmpeg_video(
        path: &Path,
        generation: u64,
        clock: &MediaClock,
        control: &Arc<AudioCallbackControl>,
        video_queue: &BoundedVideoFrameQueue,
    ) -> Result<ActiveFfmpegMedia, String> {
        let ictx = ffmpeg::format::input(path)
            .map_err(|err| format!("Failed to open video '{}': {err}", path.display()))?;

        let video_stream = ictx
            .streams()
            .best(MediaType::Video)
            .ok_or_else(|| format!("No video stream found in '{}'", path.display()))?;
        let video_stream_idx = video_stream.index();
        let tb = video_stream.time_base();
        let video_time_base = tb.numerator() as f64 / tb.denominator().max(1) as f64;

        let duration_secs = if ictx.duration() > 0 {
            Some(ictx.duration() as f64 / ffmpeg::ffi::AV_TIME_BASE as f64)
        } else {
            None
        };

        let video_ctx = ffmpeg::codec::context::Context::from_parameters(video_stream.parameters())
            .map_err(|err| format!("Failed to create video codec context: {err}"))?;
        let video_decoder = video_ctx
            .decoder()
            .video()
            .map_err(|err| format!("Failed to open video decoder: {err}"))?;

        let target_w = (video_decoder.width() & !1).max(2);
        let target_h = (video_decoder.height() & !1).max(2);
        let color_range = match video_decoder.color_range() {
            ffmpeg::util::color::Range::JPEG => VideoColorRange::FullBt709,
            _ => VideoColorRange::LimitedBt709,
        };

        let scaler = ScaleContext::get(
            video_decoder.format(),
            video_decoder.width(),
            video_decoder.height(),
            Pixel::NV12,
            target_w,
            target_h,
            ScaleFlags::BILINEAR,
        )
        .map_err(|err| format!("Failed to create NV12 swscale context: {err}"))?;

        let (audio_stream_idx, audio_decoder, audio_rate) =
            if let Some(audio_stream) = ictx.streams().best(MediaType::Audio) {
                let idx = audio_stream.index();
                let actx =
                    ffmpeg::codec::context::Context::from_parameters(audio_stream.parameters())
                        .map_err(|err| format!("Failed to create audio codec context: {err}"))?;
                let dec = actx
                    .decoder()
                    .audio()
                    .map_err(|err| format!("Failed to open video audio decoder: {err}"))?;
                let rate = dec.rate().max(1);
                (Some(idx), Some(dec), rate)
            } else {
                (None, None, INTERNAL_SAMPLE_RATE)
            };

        let (pcm_producer, pcm_consumer) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        video_queue.flush();
        clock.set_duration_secs(duration_secs);
        clock.set_position_secs(0.0);
        clock.set_decoder_eof(false);
        control.swap_pcm_consumer(pcm_consumer);

        info!(
            target: "comply::media",
            path = %path.display(),
            width = target_w,
            height = target_h,
            has_audio = audio_stream_idx.is_some(),
            ?duration_secs,
            "Opened video container via FFmpeg (NV12 GPU pipeline)"
        );

        Ok(ActiveFfmpegMedia {
            ictx,
            video_stream_idx,
            video_time_base,
            video_decoder,
            scaler,
            audio_stream_idx,
            audio_decoder,
            audio_resampler: StereoResampler::new(audio_rate, INTERNAL_SAMPLE_RATE),
            audio_scratch: Vec::with_capacity(8192),
            pcm_producer,
            pending_video: VecDeque::with_capacity(32),
            silent_frames_pushed: 0,
            color_range,
            generation,
            eof: false,
        })
    }

    pub(super) fn seek_ffmpeg(
        media: &mut ActiveFfmpegMedia,
        target_secs: f64,
        generation: u64,
        clock: &MediaClock,
        control: &Arc<AudioCallbackControl>,
        video_queue: &BoundedVideoFrameQueue,
    ) -> Result<(), String> {
        let clamped = target_secs.max(0.0);
        let ts = (clamped * ffmpeg::ffi::AV_TIME_BASE as f64) as i64;
        media
            .ictx
            .seek(ts, ..ts)
            .map_err(|err| format!("{err}"))?;

        media.video_decoder.flush();
        if let Some(ad) = media.audio_decoder.as_mut() {
            ad.flush();
        }
        media.audio_resampler.reset();
        media.pending_video.clear();
        media.silent_frames_pushed = (clamped * INTERNAL_SAMPLE_RATE as f64) as u64;
        media.generation = generation;
        media.eof = false;
        video_queue.flush();

        let (new_prod, new_cons) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        media.pcm_producer = new_prod;
        clock.set_decoder_eof(false);
        clock.set_position_secs(clamped);
        control.swap_pcm_consumer(new_cons);
        Ok(())
    }

    pub(super) fn step_ffmpeg(
        media: &mut ActiveFfmpegMedia,
        clock: &MediaClock,
        video_queue: &BoundedVideoFrameQueue,
        shutdown: &Arc<AtomicBool>,
    ) {
        while let Some(front) = media.pending_video.front() {
            if front.generation != clock.generation() {
                media.pending_video.pop_front();
                continue;
            }
            if video_queue.len() < video_queue.capacity() {
                if let Some(frame) = media.pending_video.pop_front() {
                    let _ = video_queue.try_push(frame);
                }
            } else {
                break;
            }
        }

        if media.audio_stream_idx.is_none() {
            let silence = [0.0_f32; 512 * INTERNAL_CHANNELS];
            if media.pcm_producer.vacant_len() >= silence.len() {
                let pushed = media.pcm_producer.push_slice(&silence);
                media.silent_frames_pushed = media
                    .silent_frames_pushed
                    .saturating_add((pushed / INTERNAL_CHANNELS) as u64);
            }
        }

        const MAX_PENDING_VIDEO_FRAMES: usize = 64;
        if media.pending_video.len() >= MAX_PENDING_VIDEO_FRAMES
            && (media.audio_stream_idx.is_none()
                || media.pcm_producer.occupied_len() >= (INTERNAL_SAMPLE_RATE as usize / 2))
        {
            thread::sleep(Duration::from_millis(2));
            return;
        }

        let next_packet = {
            let mut packets = media.ictx.packets();
            packets.next()
        };
        match next_packet {
            Some((stream, packet)) => {
                let idx = stream.index();
                if idx == media.video_stream_idx {
                    if media.video_decoder.send_packet(&packet).is_ok() {
                        let mut decoded = VideoFrame::empty();
                        let mut nv12_raw = VideoFrame::empty();
                        while media.video_decoder.receive_frame(&mut decoded).is_ok() {
                            let pts_raw =
                                decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                            let pts_secs = (pts_raw as f64 * media.video_time_base).max(0.0);
                            if media.scaler.run(&decoded, &mut nv12_raw).is_ok() {
                                let frame = Nv12Frame::from_nv12_strided(
                                    nv12_raw.width(),
                                    nv12_raw.height(),
                                    nv12_raw.data(0),
                                    nv12_raw.stride(0),
                                    nv12_raw.data(1),
                                    nv12_raw.stride(1),
                                    pts_secs,
                                    media.generation,
                                    media.color_range,
                                );
                                if media.pending_video.is_empty()
                                    && video_queue.len() < video_queue.capacity()
                                {
                                    let _ = video_queue.try_push(frame);
                                } else {
                                    media.pending_video.push_back(frame);
                                }
                            }
                        }
                    }
                } else if Some(idx) == media.audio_stream_idx
                    && let Some(ad) = media.audio_decoder.as_mut()
                    && ad.send_packet(&packet).is_ok()
                {
                    let mut audio_frame = AudioFrame::empty();
                    while ad.receive_frame(&mut audio_frame).is_ok() {
                        let interleaved = extract_ffmpeg_audio_f32(&audio_frame);
                        let channels = audio_frame.channels().max(1) as usize;
                        media.audio_scratch.clear();
                        media.audio_resampler.process_interleaved(
                            &interleaved,
                            channels,
                            &mut media.audio_scratch,
                        );
                        let mut offset = 0;
                        while offset < media.audio_scratch.len() {
                            if shutdown.load(Ordering::Acquire)
                                || clock.generation() != media.generation
                            {
                                break;
                            }
                            let pushed = media
                                .pcm_producer
                                .push_slice(&media.audio_scratch[offset..]);
                            offset += pushed;
                            if offset < media.audio_scratch.len() {
                                thread::sleep(Duration::from_millis(2));
                            }
                        }
                    }
                }
            }
            None => {
                let _ = media.video_decoder.send_eof();
                let mut decoded = VideoFrame::empty();
                let mut nv12_raw = VideoFrame::empty();
                while media.video_decoder.receive_frame(&mut decoded).is_ok() {
                    let pts_raw = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                    let pts_secs = (pts_raw as f64 * media.video_time_base).max(0.0);
                    if media.scaler.run(&decoded, &mut nv12_raw).is_ok() {
                        let frame = Nv12Frame::from_nv12_strided(
                            nv12_raw.width(),
                            nv12_raw.height(),
                            nv12_raw.data(0),
                            nv12_raw.stride(0),
                            nv12_raw.data(1),
                            nv12_raw.stride(1),
                            pts_secs,
                            media.generation,
                            media.color_range,
                        );
                        media.pending_video.push_back(frame);
                    }
                }
                if let Some(ad) = media.audio_decoder.as_mut() {
                    let _ = ad.send_eof();
                    let mut audio_frame = AudioFrame::empty();
                    while ad.receive_frame(&mut audio_frame).is_ok() {
                        let interleaved = extract_ffmpeg_audio_f32(&audio_frame);
                        let channels = audio_frame.channels().max(1) as usize;
                        media.audio_scratch.clear();
                        media.audio_resampler.process_interleaved(
                            &interleaved,
                            channels,
                            &mut media.audio_scratch,
                        );
                        let mut offset = 0;
                        while offset < media.audio_scratch.len() {
                            if shutdown.load(Ordering::Acquire)
                                || clock.generation() != media.generation
                            {
                                break;
                            }
                            let pushed = media
                                .pcm_producer
                                .push_slice(&media.audio_scratch[offset..]);
                            offset += pushed;
                            if offset < media.audio_scratch.len() {
                                thread::sleep(Duration::from_millis(2));
                            }
                        }
                    }
                }
                let get_gen = || clock.generation();
                while let Some(frame) = media.pending_video.pop_front() {
                    if !video_queue.push_blocking(frame, &get_gen, &shutdown) {
                        break;
                    }
                }
                media.eof = true;
                if clock.generation() == media.generation {
                    clock.set_decoder_eof(true);
                }
            }
        }
    }

    fn extract_ffmpeg_audio_f32(frame: &ffmpeg_next::util::frame::Audio) -> Vec<f32> {
        use ffmpeg_next::format::Sample;
        use ffmpeg_next::format::sample::Type;

        let samples = frame.samples();
        let channels = frame.channels().max(1) as usize;
        let mut out = Vec::with_capacity(samples * channels);

        match frame.format() {
            Sample::F32(Type::Packed) => {
                let plane = frame.plane::<f32>(0);
                out.extend_from_slice(&plane[..(samples * channels).min(plane.len())]);
            }
            Sample::F32(Type::Planar) => {
                for s in 0..samples {
                    for ch in 0..channels {
                        let plane = frame.plane::<f32>(ch);
                        out.push(plane.get(s).copied().unwrap_or(0.0));
                    }
                }
            }
            Sample::I16(Type::Packed) => {
                let plane = frame.plane::<i16>(0);
                for &v in &plane[..(samples * channels).min(plane.len())] {
                    out.push(v as f32 / i16::MAX as f32);
                }
            }
            Sample::I16(Type::Planar) => {
                for s in 0..samples {
                    for ch in 0..channels {
                        let plane = frame.plane::<i16>(ch);
                        let v = plane.get(s).copied().unwrap_or(0);
                        out.push(v as f32 / i16::MAX as f32);
                    }
                }
            }
            Sample::I32(Type::Packed) => {
                let plane = frame.plane::<i32>(0);
                for &v in &plane[..(samples * channels).min(plane.len())] {
                    out.push((v as f64 / i32::MAX as f64) as f32);
                }
            }
            Sample::I32(Type::Planar) => {
                for s in 0..samples {
                    for ch in 0..channels {
                        let plane = frame.plane::<i32>(ch);
                        let v = plane.get(s).copied().unwrap_or(0);
                        out.push((v as f64 / i32::MAX as f64) as f32);
                    }
                }
            }
            Sample::U8(Type::Packed) => {
                let plane = frame.plane::<u8>(0);
                for &v in &plane[..(samples * channels).min(plane.len())] {
                    out.push((v as f32 - 128.0) / 128.0);
                }
            }
            Sample::U8(Type::Planar) => {
                for s in 0..samples {
                    for ch in 0..channels {
                        let plane = frame.plane::<u8>(ch);
                        let v = plane.get(s).copied().unwrap_or(128);
                        out.push((v as f32 - 128.0) / 128.0);
                    }
                }
            }
            Sample::F64(Type::Packed) => {
                let plane = frame.plane::<f64>(0);
                for &v in &plane[..(samples * channels).min(plane.len())] {
                    out.push(v as f32);
                }
            }
            Sample::F64(Type::Planar) => {
                for s in 0..samples {
                    for ch in 0..channels {
                        let plane = frame.plane::<f64>(ch);
                        out.push(plane.get(s).copied().unwrap_or(0.0) as f32);
                    }
                }
            }
            _ => {
                out.resize(samples * channels, 0.0);
            }
        }

        out
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod cli_backend {
    use super::*;

    #[cfg(target_os = "windows")]
    fn configure_background_cmd(cmd: &mut Command) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    #[cfg(not(target_os = "windows"))]
    fn configure_background_cmd(_cmd: &mut Command) {}

    pub(super) fn resolve_tool_binary(name: &str) -> PathBuf {
        let exe_name = if cfg!(target_os = "windows") {
            format!("{name}.exe")
        } else {
            name.to_string()
        };
        if let Ok(curr_exe) = std::env::current_exe()
            && let Some(dir) = curr_exe.parent()
        {
            let colocated = dir.join(&exe_name);
            if colocated.is_file() {
                return colocated;
            }
        }
        PathBuf::from(name)
    }

    #[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
    pub(super) fn has_cli_tools(ffprobe_bin: &Path, ffmpeg_bin: &Path) -> bool {
        let mut probe_cmd = Command::new(ffprobe_bin);
        configure_background_cmd(&mut probe_cmd);
        let probe_ok = probe_cmd
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !probe_ok {
            return false;
        }
        let mut ff_cmd = Command::new(ffmpeg_bin);
        configure_background_cmd(&mut ff_cmd);
        ff_cmd
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn parse_rate_fraction(raw: &str) -> Option<f64> {
        let trimmed = raw.trim();
        if let Some((num_s, den_s)) = trimmed.split_once('/') {
            let num: f64 = num_s.parse().ok()?;
            let den: f64 = den_s.parse().ok()?;
            if den > 0.0 && num > 0.0 {
                let fps = num / den;
                if (0.5..=240.0).contains(&fps) {
                    return Some(fps);
                }
            }
            None
        } else {
            let fps: f64 = trimmed.parse().ok()?;
            if (0.5..=240.0).contains(&fps) {
                Some(fps)
            } else {
                None
            }
        }
    }

    #[derive(Debug, Clone)]
    pub(super) struct ProbedVideoInfo {
        width: u32,
        height: u32,
        fps: f64,
        duration_secs: Option<f64>,
        color_range: VideoColorRange,
        has_audio: bool,
    }

    pub(super) fn probe_video(ffprobe_bin: &Path, path: &Path) -> Result<ProbedVideoInfo, String> {
        let mut cmd = Command::new(ffprobe_bin);
        configure_background_cmd(&mut cmd);
        let output = cmd
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-show_entries",
                "stream=codec_type,width,height,r_frame_rate,avg_frame_rate,color_range",
                "-of",
                "default=noprint_wrappers=1",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                format!(
                    "Failed to run ffprobe for '{}': {err}. Install FFmpeg on PATH or rebuild with `--features video-ffmpeg`.",
                    path.display()
                )
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "ffprobe failed for '{}': {}",
                path.display(),
                stderr.trim()
            ));
        }

        let text = String::from_utf8_lossy(&output.stdout);
        let mut in_video_stream = false;
        let mut width: Option<u32> = None;
        let mut height: Option<u32> = None;
        let mut avg_fps: Option<f64> = None;
        let mut r_fps: Option<f64> = None;
        let mut duration_secs: Option<f64> = None;
        let mut color_range = VideoColorRange::LimitedBt709;
        let mut has_audio = false;

        for line in text.lines() {
            let Some((key, val)) = line.trim().split_once('=') else {
                continue;
            };
            match key {
                "codec_type" => {
                    in_video_stream = val == "video";
                    if val == "audio" {
                        has_audio = true;
                    }
                }
                "width" if in_video_stream && width.is_none() => {
                    if let Ok(w) = val.parse::<u32>() {
                        width = Some((w & !1).max(2));
                    }
                }
                "height" if in_video_stream && height.is_none() => {
                    if let Ok(h) = val.parse::<u32>() {
                        height = Some((h & !1).max(2));
                    }
                }
                "avg_frame_rate" if in_video_stream && avg_fps.is_none() => {
                    avg_fps = parse_rate_fraction(val);
                }
                "r_frame_rate" if in_video_stream && r_fps.is_none() => {
                    r_fps = parse_rate_fraction(val);
                }
                "color_range" if in_video_stream => {
                    if val.eq_ignore_ascii_case("pc") || val.eq_ignore_ascii_case("jpeg") {
                        color_range = VideoColorRange::FullBt709;
                    }
                }
                "duration" if duration_secs.is_none() => {
                    if let Ok(d) = val.parse::<f64>()
                        && d.is_finite()
                        && d > 0.0
                    {
                        duration_secs = Some(d);
                    }
                }
                _ => {}
            }
        }

        let w = width.ok_or_else(|| format!("No video stream found in '{}'", path.display()))?;
        let h = height.ok_or_else(|| format!("No video height found in '{}'", path.display()))?;
        let fps = avg_fps.or(r_fps).unwrap_or(30.0);

        Ok(ProbedVideoInfo {
            width: w,
            height: h,
            fps,
            duration_secs,
            color_range,
            has_audio,
        })
    }

    pub(super) struct ActiveCliVideo {
        pub(super) path: PathBuf,
        pub(super) info: ProbedVideoInfo,
        pub(super) generation: u64,
        start_secs: f64,
        frame_index: u64,
        video_child: Child,
        video_stdout: BufReader<ChildStdout>,
        stop_audio: Arc<AtomicBool>,
        audio_thread: Option<JoinHandle<()>>,
        pub(super) video_eof: bool,
    }

    impl Drop for ActiveCliVideo {
        fn drop(&mut self) {
            self.stop_audio.store(true, Ordering::Release);
            let _ = self.video_child.kill();
            let _ = self.video_child.wait();
            if let Some(handle) = self.audio_thread.take() {
                let _ = handle.join();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_cli_session(
        ffmpeg_bin: &Path,
        path: &Path,
        info: ProbedVideoInfo,
        start_secs: f64,
        generation: u64,
        clock: &MediaClock,
        control: &Arc<AudioCallbackControl>,
        video_queue: &BoundedVideoFrameQueue,
        global_shutdown: &Arc<AtomicBool>,
    ) -> Result<ActiveCliVideo, String> {
        let mut vcmd = Command::new(ffmpeg_bin);
        configure_background_cmd(&mut vcmd);
        vcmd.args(["-v", "error", "-nostdin"]);
        if start_secs > 0.001 {
            vcmd.args(["-ss", &format!("{start_secs:.3}")]);
        }
        let scale_filter = format!("scale={}:{}", info.width, info.height);
        vcmd.arg("-i")
            .arg(path)
            .args([
                "-an",
                "-sn",
                "-dn",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "nv12",
                "-vf",
                &scale_filter,
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut video_child = vcmd.spawn().map_err(|err| {
            format!(
                "Failed to spawn ffmpeg video decoder for '{}': {err}",
                path.display()
            )
        })?;
        let video_stdout = video_child
            .stdout
            .take()
            .ok_or_else(|| "Failed to capture ffmpeg video stdout pipe".to_string())?;

        let (mut pcm_producer, pcm_consumer) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        video_queue.flush();
        clock.set_duration_secs(info.duration_secs);
        clock.set_position_secs(start_secs);
        clock.set_decoder_eof(false);
        control.swap_pcm_consumer(pcm_consumer);

        let stop_audio = Arc::new(AtomicBool::new(false));
        let stop_audio_bg = Arc::clone(&stop_audio);
        let global_shutdown_bg = Arc::clone(global_shutdown);
        let clock_bg = clock.clone();
        let ffmpeg_bg = ffmpeg_bin.to_path_buf();
        let path_bg = path.to_path_buf();
        let has_audio = info.has_audio;
        let duration_secs = info.duration_secs;

        let audio_thread = thread::Builder::new()
            .name("comply-video-audio-pipe".into())
            .spawn(move || {
                if has_audio {
                    let mut acmd = Command::new(&ffmpeg_bg);
                    configure_background_cmd(&mut acmd);
                    acmd.args(["-v", "error", "-nostdin"]);
                    if start_secs > 0.001 {
                        acmd.args(["-ss", &format!("{start_secs:.3}")]);
                    }
                    acmd.arg("-i")
                        .arg(&path_bg)
                        .args([
                            "-vn", "-sn", "-dn", "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1",
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null());

                    if let Ok(mut achild) = acmd.spawn() {
                        if let Some(mut aout) = achild.stdout.take() {
                            const STEREO_FRAME_BYTES: usize = 4 * INTERNAL_CHANNELS;
                            let mut raw_buf = [0u8; 4096 + STEREO_FRAME_BYTES];
                            let mut carry_len = 0usize;
                            let mut samples = Vec::with_capacity(1024 + INTERNAL_CHANNELS);
                            loop {
                                if stop_audio_bg.load(Ordering::Acquire)
                                    || global_shutdown_bg.load(Ordering::Acquire)
                                    || clock_bg.generation() != generation
                                {
                                    break;
                                }
                                match aout.read(&mut raw_buf[carry_len..]) {
                                    Ok(0) => {
                                        if clock_bg.generation() == generation {
                                            clock_bg.set_decoder_eof(true);
                                        }
                                        break;
                                    }
                                    Ok(n) => {
                                        let total = carry_len + n;
                                        let valid_bytes = total - (total % STEREO_FRAME_BYTES);
                                        samples.clear();
                                        for chunk in raw_buf[..valid_bytes].chunks_exact(4) {
                                            let s = f32::from_le_bytes([
                                                chunk[0], chunk[1], chunk[2], chunk[3],
                                            ]);
                                            samples.push(if s.is_finite() { s } else { 0.0 });
                                        }
                                        let rem = total - valid_bytes;
                                        if rem > 0 {
                                            raw_buf.copy_within(valid_bytes..total, 0);
                                        }
                                        carry_len = rem;

                                        let mut off = 0;
                                        while off < samples.len() {
                                            if stop_audio_bg.load(Ordering::Acquire)
                                                || global_shutdown_bg.load(Ordering::Acquire)
                                                || clock_bg.generation() != generation
                                            {
                                                break;
                                            }
                                            let pushed = pcm_producer.push_slice(&samples[off..]);
                                            if pushed == 0 {
                                                thread::sleep(Duration::from_millis(2));
                                            } else {
                                                off += pushed;
                                            }
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                        }
                        let _ = achild.kill();
                        let _ = achild.wait();
                    }
                } else {
                    let silence = [0.0_f32; 1024];
                    let max_samples = duration_secs.map(|d| {
                        let rem = (d - start_secs).max(0.0);
                        (rem * INTERNAL_SAMPLE_RATE as f64) as u64 * INTERNAL_CHANNELS as u64
                    });
                    let mut pushed_total: u64 = 0;
                    loop {
                        if stop_audio_bg.load(Ordering::Acquire)
                            || global_shutdown_bg.load(Ordering::Acquire)
                            || clock_bg.generation() != generation
                        {
                            break;
                        }
                        if let Some(limit) = max_samples
                            && pushed_total >= limit
                        {
                            if clock_bg.generation() == generation {
                                clock_bg.set_decoder_eof(true);
                            }
                            break;
                        }
                        let to_push = match max_samples {
                            Some(limit) => (limit - pushed_total).min(silence.len() as u64) as usize,
                            None => silence.len(),
                        };
                        let pushed = pcm_producer.push_slice(&silence[..to_push]);
                        if pushed == 0 {
                            thread::sleep(Duration::from_millis(2));
                        } else {
                            pushed_total += pushed as u64;
                        }
                    }
                }
            })
            .ok();

        info!(
            target: "comply::media",
            path = %path.display(),
            width = info.width,
            height = info.height,
            fps = info.fps,
            has_audio = info.has_audio,
            ?info.duration_secs,
            start_secs,
            "Opened video container via FFmpeg CLI NV12 pipeline"
        );

        Ok(ActiveCliVideo {
            path: path.to_path_buf(),
            info,
            generation,
            start_secs,
            frame_index: 0,
            video_child,
            video_stdout: BufReader::with_capacity(1024 * 512, video_stdout),
            stop_audio,
            audio_thread,
            video_eof: false,
        })
    }

    pub(super) fn step_cli(
        media: &mut ActiveCliVideo,
        clock: &MediaClock,
        video_queue: &BoundedVideoFrameQueue,
        shutdown: &Arc<AtomicBool>,
    ) {
        if media.video_eof || clock.generation() != media.generation {
            return;
        }

        let w = media.info.width as usize;
        let h = media.info.height as usize;
        let y_len = w * h;
        let uv_len = w * (h / 2);
        let mut y_plane = vec![0u8; y_len];
        let mut uv_plane = vec![0u8; uv_len];

        if media.video_stdout.read_exact(&mut y_plane).is_err()
            || media.video_stdout.read_exact(&mut uv_plane).is_err()
        {
            media.video_eof = true;
            if !media.info.has_audio && clock.generation() == media.generation {
                clock.set_decoder_eof(true);
            }
            return;
        }

        let pts_secs = media.start_secs + (media.frame_index as f64) / media.info.fps;
        media.frame_index = media.frame_index.saturating_add(1);

        let frame = Nv12Frame {
            width: media.info.width,
            height: media.info.height,
            pts_secs,
            generation: media.generation,
            color_range: media.info.color_range,
            y_plane,
            uv_plane,
        };

        let get_gen = || clock.generation();
        let _ = video_queue.push_blocking(frame, &get_gen, shutdown);
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::Duration;

    use ringbuf::HeapRb;
    use ringbuf::traits::Split;

    use super::*;
    use crate::audio_output::AudioOutputProcessor;
    use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE};
    use crate::video_frame::{VIDEO_FRAME_QUEUE_CAPACITY, VideoSyncPop};

    #[test]
    fn backend_preference_labels_and_summary_are_consistent() {
        assert_eq!(VideoBackendPreference::Auto.label(), "Auto");
        assert_eq!(
            VideoBackendPreference::WindowsMf.label(),
            "Windows Media Foundation"
        );
        assert_eq!(VideoBackendPreference::Ffmpeg.label(), "FFmpeg (Linked)");
        assert_eq!(VideoBackendPreference::FfmpegCli.label(), "FFmpeg CLI");
        assert!(!active_video_backend_summary(VideoBackendPreference::Auto).is_empty());
    }

    #[test]
    fn video_decoder_worker_decodes_mp4_into_nv12_frames_and_synced_stereo_audio() {
        // Generate a tiny 1-second synthetic MP4 (64x48 color bars + 440 Hz stereo audio) via ffmpeg.
        // Skips gracefully on CI runners that don't have the `ffmpeg` CLI installed.
        let dir = tempfile::tempdir().expect("tempdir");
        let mp4_path = dir.path().join("synthetic_test.mp4");

        let gen_result = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1.0:size=64x48:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1.0",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
                "-ac",
                "2",
            ])
            .arg(&mp4_path)
            .status();

        let Ok(status) = gen_result else {
            return;
        };
        if !status.success() || !mp4_path.is_file() {
            return;
        }

        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let video_queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);

        let (_dummy_prod, dummy_cons) = HeapRb::<f32>::new(64).split();
        let (tap_prod, _tap_cons) = HeapRb::<f32>::new(48_000 * INTERNAL_CHANNELS).split();
        let mut processor =
            AudioOutputProcessor::new(dummy_cons, tap_prod, clock.clone(), Arc::clone(&control));

        let worker = VideoDecoderWorker::spawn(
            video_queue.clone(),
            clock.clone(),
            Arc::clone(&control),
        );

        let gen_id = clock.bump_generation();
        worker.send(VideoDecoderCommand::Load {
            path: mp4_path,
            autoplay: true,
            generation: gen_id,
        });

        let mut audio_out = vec![0.0_f32; 1024 * INTERNAL_CHANNELS];
        let mut received_video_frames = 0usize;
        let mut max_audio_peak = 0.0_f32;

        for _ in 0..150 {
            processor.render_stereo_48k(&mut audio_out);
            for &s in &audio_out {
                max_audio_peak = max_audio_peak.max(s.abs());
            }

            let pts = clock.position_secs();
            if let VideoSyncPop::Present { frame, .. } = video_queue.pop_for_pts(pts, gen_id) {
                assert_eq!(frame.width, 64);
                assert_eq!(frame.height, 48);
                assert_eq!(frame.y_plane.len(), 64 * 48);
                assert_eq!(frame.uv_plane.len(), 64 * 24);
                received_video_frames += 1;
            }

            if received_video_frames >= 5 && max_audio_peak > 0.05 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        assert!(
            received_video_frames >= 5,
            "expected decoded NV12 frames from MP4; got {received_video_frames}, err={:?}",
            worker.take_last_error()
        );
        assert!(
            max_audio_peak > 0.05,
            "expected audible 440 Hz stereo audio from MP4; peak={max_audio_peak}"
        );
        assert!(
            clock.position_secs() > 0.05,
            "MediaClock should advance during MP4 playback; pos={}",
            clock.position_secs()
        );

        // Verify Seek flushes queue & delivers frames at >= 0.45s.
        let seek_gen = clock.bump_generation();
        video_queue.flush();
        worker.send(VideoDecoderCommand::Seek {
            target_secs: 0.50,
            generation: seek_gen,
        });
        let mut got_seeked_frame = false;
        for _ in 0..100 {
            processor.render_stereo_48k(&mut audio_out);
            let pts = clock.position_secs();
            if let VideoSyncPop::Present { frame, .. } = video_queue.pop_for_pts(pts, seek_gen) {
                assert!(
                    frame.pts_secs >= 0.45,
                    "seeked frame PTS should be >= 0.45s, got {}",
                    frame.pts_secs
                );
                got_seeked_frame = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(got_seeked_frame, "expected seeked NV12 frame after seek to 0.50s");
    }
}
