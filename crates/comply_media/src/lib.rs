pub mod audio_output;
pub mod clock;
pub mod decoder;
pub mod dsp_tap;
pub mod memory_audio;
pub mod resampler;
pub mod sidecar;
pub mod video_decoder;
pub mod video_frame;
#[cfg(all(target_os = "windows", feature = "video-windows-mf"))]
pub(crate) mod video_mf;
pub mod video_projection;
#[cfg(target_arch = "wasm32")]
pub mod web_audio;
pub mod web_video;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::app::{App, Plugin, PreUpdate, Update};
use bevy::ecs::message::{Message, MessageReader, MessageWriter};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Local, Res, ResMut};
use comply_safety::{
    AudioSafetyFadeCommand, ComplySet, EMERGENCY_AUDIO_FADE_MS, EmergencyEjectEvent, SafetyConfig,
};
use ringbuf::HeapRb;
use ringbuf::traits::Split;
use tracing::{info, warn};

#[cfg(not(target_arch = "wasm32"))]
pub use audio_output::CpalOutputEngine;
pub use audio_output::{
    AudioCallbackControl, AudioOutputProcessor, AuxAudioSource, PLAY_FADE_IN_MS, STOP_FADE_OUT_MS,
};
pub use clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, MediaClock, PlaybackState};
pub use decoder::{AudioDecoderWorker, DecoderCommand, PCM_RING_CAPACITY_SAMPLES};
pub use dsp_tap::{DSP_TAP_CAPACITY_SAMPLES, DspAudioTap};
pub use memory_audio::{
    DecodedMemoryAudio, InMemoryAudioPlayer, interleave_and_resample_to_48k_stereo,
};
pub use resampler::StereoResampler;
pub use sidecar::{
    CueHapticPulse, CueTimeline, MantraTextStyle, SUPPORTED_SIDECAR_EXTENSIONS, SidecarDefaults,
    SidecarKind, TimelineCue, is_supported_sidecar_filename, parse_comply_toml, parse_hex_rgb,
    parse_lrc, parse_srt, sidecar_kind_from_filename,
};
pub use video_decoder::{
    VideoBackendPreference, VideoDecoderCommand, VideoDecoderWorker, active_video_backend_summary,
};
pub use video_frame::{
    AV_SYNC_TOLERANCE_SECS, BoundedVideoFrameQueue, Nv12Frame, VIDEO_FRAME_QUEUE_CAPACITY,
    VideoColorRange, VideoFrameChannel, VideoSyncPop,
};
pub use video_projection::{
    BORDER_LIGHT_ZONE_COUNT, BorderLightZone, VideoBorderPalette, VideoProjectionMode,
    VideoProjectionSpec, VideoStereoLayout, detect_video_projection_from_path,
    sample_nv12_border_palette, sample_rgba_border_palette,
};
pub use web_video::WebVideoFrameState;

/// Supported audio file extensions for pure-Rust Symphonia playback.
pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] =
    &["mp3", "flac", "ogg", "wav", "m4a", "aac", "opus"];

/// Supported video file extensions decoded via Windows Media Foundation (`video-windows-mf`) or FFmpeg.
pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mkv", "webm", "mov", "wmv"];

/// Classification of the currently loaded user media asset.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum MediaKind {
    #[default]
    None,
    AudioOnly,
    FlatVideo,
    Vr180Sbs,
    Vr180Tb,
    Vr360Mono,
    Vr360Sbs,
    Vr360Tb,
}

impl MediaKind {
    /// Returns `true` when this media kind carries a video stream.
    pub const fn is_video(self) -> bool {
        matches!(
            self,
            Self::FlatVideo
                | Self::Vr180Sbs
                | Self::Vr180Tb
                | Self::Vr360Mono
                | Self::Vr360Sbs
                | Self::Vr360Tb
        )
    }

    /// Infers [`MediaKind`] from a file path extension and VR projection filename hints.
    pub fn from_path(path: &Path) -> Self {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return Self::AudioOnly;
        };
        let lower = ext.to_ascii_lowercase();
        if SUPPORTED_AUDIO_EXTENSIONS.contains(&lower.as_str()) {
            Self::AudioOnly
        } else if SUPPORTED_VIDEO_EXTENSIONS.contains(&lower.as_str()) {
            detect_video_projection_from_path(path).to_media_kind()
        } else {
            Self::AudioOnly
        }
    }
}

/// Public diagnostic snapshot describing the configured video backend preference
/// and the decoder backend active for the currently opened video container (`FEAT-51`).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveVideoBackendInfo {
    pub preference: VideoBackendPreference,
    pub active_backend: Option<String>,
}

/// Public state describing the currently loaded user media session.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaSessionHandle {
    pub path: Option<PathBuf>,
    pub kind: MediaKind,
    pub last_error: Option<String>,
}

/// Command to load a local audio or video file into the media engine.
#[derive(Message, Debug, Clone)]
pub struct LoadMediaCommand {
    pub path: PathBuf,
    pub autoplay: bool,
}

/// Command to decode and play local compressed audio bytes held strictly in RAM (`FEAT-48`).
#[derive(Message, Debug, Clone)]
pub struct LoadMemoryAudioCommand {
    pub name: String,
    pub bytes: Vec<u8>,
    pub autoplay: bool,
}

/// Command to load pre-decoded 48 kHz interleaved stereo PCM directly in RAM (`FEAT-48`).
#[derive(Message, Debug, Clone)]
pub struct LoadMemoryPcmCommand {
    pub name: String,
    pub pcm_48k_stereo: Vec<f32>,
    pub autoplay: bool,
}

/// Command to parse and apply manually attached in-memory sidecar files (`FEAT-48`).
#[derive(Message, Debug, Clone)]
pub struct LoadMemorySidecarCommand {
    pub files: Vec<(String, String)>,
}

/// Command to open a local browser `HtmlVideoElement` via a privacy-preserving `blob:` ObjectURL (`FEAT-49`).
#[derive(Message, Debug, Clone)]
pub struct LoadWebVideoCommand {
    pub name: String,
    pub object_url: String,
    pub autoplay: bool,
}

/// Transport control commands for the active media session.
#[derive(Message, Debug, Clone, Copy)]
pub enum MediaTransportCommand {
    Play,
    Pause,
    TogglePlayPause,
    SeekSecs(f64),
    Stop {
        fade_ms: u32,
    },
    /// Completely unloads any prior media/sidecar so open-ended sessions run cleanly media-free (`FEAT-46`).
    Unload,
    SetVolume(f32),
}

/// Emitted once whenever active media playback finishes naturally at EOF.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct MediaPlaybackEndedEvent;

/// Internal Bevy resource owning decoder worker handles and lock-free audio callback controls.
/// Shared resource allowing `comply_dsp` to install the real-time chamber SFX & entrainment synth bus.
#[derive(Resource, Clone)]
pub struct AudioAuxBusHandle(pub Arc<AudioCallbackControl>);

#[derive(Resource)]
struct MediaEngineRuntime {
    audio_worker: AudioDecoderWorker,
    video_worker: VideoDecoderWorker,
    video_queue: BoundedVideoFrameQueue,
    control: Arc<AudioCallbackControl>,
    memory_player: Mutex<InMemoryAudioPlayer>,
    pending_decoded_audio: Arc<Mutex<Option<DecodedMemoryAudio>>>,
}

/// Threaded media decoding (audio + NV12 video), CPAL hardware output, master clock, and DSP tap plugin.
pub struct ComplyMediaPlugin {
    pub enable_hardware_audio: bool,
    pub video_backend: VideoBackendPreference,
}

impl Default for ComplyMediaPlugin {
    fn default() -> Self {
        Self {
            enable_hardware_audio: true,
            video_backend: VideoBackendPreference::Auto,
        }
    }
}

impl ComplyMediaPlugin {
    /// Constructs a headless media plugin suitable for deterministic unit tests without OS audio devices.
    pub fn headless() -> Self {
        Self {
            enable_hardware_audio: false,
            video_backend: VideoBackendPreference::Auto,
        }
    }

    /// Overrides the preferred video decoder backend (`Auto`, `WindowsMf`, `Ffmpeg`, `FfmpegCli`).
    pub fn with_video_backend(mut self, video_backend: VideoBackendPreference) -> Self {
        self.video_backend = video_backend;
        self
    }
}

impl Plugin for ComplyMediaPlugin {
    fn build(&self, app: &mut App) {
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let pcm_rb = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES);
        let (pcm_prod, pcm_cons) = pcm_rb.split();
        let (tap_prod, dsp_tap) = DspAudioTap::create_pair();
        let video_queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);

        let audio_worker = AudioDecoderWorker::spawn(pcm_prod, clock.clone(), Arc::clone(&control));
        let video_worker = VideoDecoderWorker::spawn_with_backend(
            video_queue.clone(),
            clock.clone(),
            Arc::clone(&control),
            self.video_backend,
        );
        let processor =
            AudioOutputProcessor::new(pcm_cons, tap_prod, clock.clone(), Arc::clone(&control));

        if self.enable_hardware_audio {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let output_engine = CpalOutputEngine::start(processor);
                app.insert_non_send(output_engine);
            }
            #[cfg(target_arch = "wasm32")]
            {
                let output_engine = web_audio::WebAudioOutputEngine::start(processor);
                app.insert_non_send(output_engine);
            }
        } else {
            app.insert_non_send(processor);
        }

        #[cfg(target_arch = "wasm32")]
        app.insert_non_send(web_video::WebVideoEngine::new());

        app.add_message::<LoadMediaCommand>()
            .add_message::<LoadMemoryAudioCommand>()
            .add_message::<LoadMemoryPcmCommand>()
            .add_message::<LoadMemorySidecarCommand>()
            .add_message::<LoadWebVideoCommand>()
            .add_message::<MediaTransportCommand>()
            .add_message::<MediaPlaybackEndedEvent>()
            .insert_resource(clock)
            .insert_resource(dsp_tap)
            .insert_resource(VideoFrameChannel {
                queue: video_queue.clone(),
            })
            .insert_resource(AudioAuxBusHandle(Arc::clone(&control)))
            .init_resource::<MediaSessionHandle>()
            .insert_resource(ActiveVideoBackendInfo {
                preference: self.video_backend,
                active_backend: None,
            })
            .init_resource::<CueTimeline>()
            .init_resource::<WebVideoFrameState>()
            .insert_resource(MediaEngineRuntime {
                audio_worker,
                video_worker,
                video_queue,
                control,
                memory_player: Mutex::new(InMemoryAudioPlayer::new()),
                pending_decoded_audio: Arc::new(Mutex::new(None)),
            })
            .add_systems(
                PreUpdate,
                handle_safety_audio_fade.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(
                Update,
                (
                    sync_safety_volume_cap,
                    process_media_commands,
                    poll_decoder_status_and_eof,
                )
                    .chain()
                    .in_set(ComplySet::MediaSync),
            );
        #[cfg(target_arch = "wasm32")]
        if self.enable_hardware_audio {
            app.add_systems(
                Update,
                pump_web_audio_output
                    .after(poll_decoder_status_and_eof)
                    .in_set(ComplySet::MediaSync),
            );
        }

        info!(
            target: "comply::media",
            audio_symphonia = cfg!(feature = "audio-symphonia"),
            video_windows_mf = cfg!(all(target_os = "windows", feature = "video-windows-mf")),
            video_ffmpeg = cfg!(feature = "video-ffmpeg"),
            video_backend = ?self.video_backend,
            hardware_audio = self.enable_hardware_audio,
            "Initialized ComplyMediaPlugin"
        );
    }
}

fn handle_safety_audio_fade(
    mut fade_cmds: MessageReader<AudioSafetyFadeCommand>,
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    clock: Res<MediaClock>,
    runtime: Res<MediaEngineRuntime>,
    mut web_video_state: ResMut<WebVideoFrameState>,
    #[cfg(target_arch = "wasm32")] mut web_audio: Option<
        bevy::ecs::system::NonSendMut<web_audio::WebAudioOutputEngine>,
    >,
    #[cfg(target_arch = "wasm32")] mut web_video_engine: Option<
        bevy::ecs::system::NonSendMut<web_video::WebVideoEngine>,
    >,
) {
    let mut fade_ms: Option<u32> = None;

    for cmd in fade_cmds.read() {
        fade_ms = Some(
            fade_ms
                .map(|m| m.min(cmd.fade_duration_ms))
                .unwrap_or(cmd.fade_duration_ms),
        );
    }
    for _ in eject_events.read() {
        fade_ms = Some(fade_ms.unwrap_or(EMERGENCY_AUDIO_FADE_MS));
    }

    if let Some(ms) = fade_ms {
        let generation = clock.bump_generation();
        runtime
            .audio_worker
            .send(DecoderCommand::Stop { generation });
        runtime
            .video_worker
            .send(VideoDecoderCommand::Stop { generation });
        if let Ok(mut player) = runtime.memory_player.lock() {
            player.stop(false);
        }
        if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
            *pending = None;
        }
        web_video_state.reset();
        #[cfg(target_arch = "wasm32")]
        if let Some(v_engine) = web_video_engine.as_deref_mut() {
            v_engine.stop_and_revoke(ms, true, &clock, &mut web_video_state);
        }
        runtime.video_queue.flush();
        runtime.control.request_emergency_fade(ms);
        #[cfg(target_arch = "wasm32")]
        if let Some(engine) = web_audio.as_deref_mut() {
            engine.trigger_emergency_fade(ms);
        }
        info!(
            target: "comply::media",
            fade_ms = ms,
            "Applied immediate safety audio ramp-to-zero and flushed video queue"
        );
    }
}

#[cfg(target_arch = "wasm32")]
fn pump_web_audio_output(
    safety: Res<SafetyConfig>,
    mut web_audio: Option<bevy::ecs::system::NonSendMut<web_audio::WebAudioOutputEngine>>,
) {
    let Some(engine) = web_audio.as_deref_mut() else {
        return;
    };
    if !safety.emergency_triggered {
        engine.clear_emergency_fade();
    }
    engine.pump();
}

fn sync_safety_volume_cap(
    safety: Res<SafetyConfig>,
    clock: Res<MediaClock>,
    runtime: Res<MediaEngineRuntime>,
) {
    clock.set_volume_cap(safety.master_volume_cap);
    if !safety.emergency_triggered {
        runtime.control.set_aux_emergency_muted(false);
    }
}

#[allow(clippy::too_many_arguments)]
fn process_media_commands(
    mut load_cmds: MessageReader<LoadMediaCommand>,
    mut load_mem_audio_cmds: MessageReader<LoadMemoryAudioCommand>,
    mut load_mem_pcm_cmds: MessageReader<LoadMemoryPcmCommand>,
    mut load_sidecar_cmds: MessageReader<LoadMemorySidecarCommand>,
    mut load_web_video_cmds: MessageReader<LoadWebVideoCommand>,
    mut transport_cmds: MessageReader<MediaTransportCommand>,
    safety: Res<SafetyConfig>,
    clock: Res<MediaClock>,
    runtime: Res<MediaEngineRuntime>,
    mut session: ResMut<MediaSessionHandle>,
    mut cue_timeline: ResMut<CueTimeline>,
    mut web_video_state: ResMut<WebVideoFrameState>,
    #[cfg(target_arch = "wasm32")] mut web_audio: Option<
        bevy::ecs::system::NonSendMut<web_audio::WebAudioOutputEngine>,
    >,
    #[cfg(target_arch = "wasm32")] mut web_video_engine: Option<
        bevy::ecs::system::NonSendMut<web_video::WebVideoEngine>,
    >,
) {
    for load in load_cmds.read() {
        if safety.emergency_triggered {
            warn!(
                target: "comply::media",
                path = %load.path.display(),
                "Ignored LoadMediaCommand while emergency eject is active"
            );
            continue;
        }
        let generation = clock.bump_generation();
        if let Ok(mut player) = runtime.memory_player.lock() {
            player.stop(true);
        }
        if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
            *pending = None;
        }
        web_video_state.reset();
        #[cfg(target_arch = "wasm32")]
        if let Some(v_engine) = web_video_engine.as_deref_mut() {
            v_engine.stop_and_revoke(0, false, &clock, &mut web_video_state);
        }
        let kind = MediaKind::from_path(&load.path);
        session.path = Some(load.path.clone());
        session.kind = kind;
        session.last_error = None;
        *cue_timeline = CueTimeline::discover_for_media(&load.path);
        runtime.video_queue.flush();

        if kind.is_video() {
            runtime
                .audio_worker
                .send(DecoderCommand::Stop { generation });
            runtime.video_worker.send(VideoDecoderCommand::Load {
                path: load.path.clone(),
                autoplay: load.autoplay,
                generation,
            });
        } else {
            runtime
                .video_worker
                .send(VideoDecoderCommand::Stop { generation });
            runtime.audio_worker.send(DecoderCommand::Load {
                path: load.path.clone(),
                autoplay: load.autoplay,
                generation,
            });
        }
    }

    for load in load_mem_audio_cmds.read() {
        if safety.emergency_triggered {
            warn!(
                target: "comply::media",
                name = %load.name,
                "Ignored LoadMemoryAudioCommand while emergency eject is active"
            );
            continue;
        }
        let generation = clock.bump_generation();
        runtime
            .audio_worker
            .send(DecoderCommand::Stop { generation });
        runtime
            .video_worker
            .send(VideoDecoderCommand::Stop { generation });
        if let Ok(mut player) = runtime.memory_player.lock() {
            player.stop(true);
        }
        if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
            *pending = None;
        }
        web_video_state.reset();
        #[cfg(target_arch = "wasm32")]
        if let Some(v_engine) = web_video_engine.as_deref_mut() {
            v_engine.stop_and_revoke(0, false, &clock, &mut web_video_state);
        }
        runtime.video_queue.flush();

        session.path = Some(PathBuf::from(&load.name));
        session.kind = MediaKind::AudioOnly;
        session.last_error = None;
        *cue_timeline = CueTimeline::default();
        clock.set_position_secs(0.0);
        clock.set_duration_secs(None);
        clock.set_decoder_eof(false);
        clock.set_state(PlaybackState::Loading);

        #[cfg(target_arch = "wasm32")]
        {
            if let Some(engine) = web_audio.as_deref_mut() {
                engine.unlock_on_user_gesture();
                engine.decode_audio_bytes_async(
                    load.bytes.clone(),
                    generation,
                    load.autoplay,
                    Arc::clone(&runtime.pending_decoded_audio),
                );
            } else {
                clock.set_state(PlaybackState::Error);
                session.last_error =
                    Some("Web Audio output engine unavailable to decode local audio.".to_string());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            #[cfg(feature = "audio-symphonia")]
            match memory_audio::decode_audio_bytes_symphonia(load.bytes.clone(), &load.name) {
                Ok(pcm) => {
                    if let Ok(mut player) = runtime.memory_player.lock() {
                        player.load_stereo_48k(
                            pcm,
                            load.autoplay,
                            generation,
                            &clock,
                            &runtime.control,
                        );
                    }
                }
                Err(err) => {
                    clock.set_state(PlaybackState::Error);
                    session.last_error = Some(err);
                }
            }
            #[cfg(not(feature = "audio-symphonia"))]
            {
                let _ = load.autoplay;
                clock.set_state(PlaybackState::Error);
                session.last_error =
                    Some("No in-memory audio decoder enabled in this build.".to_string());
            }
        }
    }

    for load in load_mem_pcm_cmds.read() {
        if safety.emergency_triggered {
            continue;
        }
        let generation = clock.bump_generation();
        runtime
            .audio_worker
            .send(DecoderCommand::Stop { generation });
        runtime
            .video_worker
            .send(VideoDecoderCommand::Stop { generation });
        if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
            *pending = None;
        }
        web_video_state.reset();
        #[cfg(target_arch = "wasm32")]
        if let Some(v_engine) = web_video_engine.as_deref_mut() {
            v_engine.stop_and_revoke(0, false, &clock, &mut web_video_state);
        }
        runtime.video_queue.flush();

        session.path = Some(PathBuf::from(&load.name));
        session.kind = MediaKind::AudioOnly;
        session.last_error = None;
        *cue_timeline = CueTimeline::default();
        clock.set_state(PlaybackState::Loading);

        if let Ok(mut player) = runtime.memory_player.lock() {
            player.load_stereo_48k(
                load.pcm_48k_stereo.clone(),
                load.autoplay,
                generation,
                &clock,
                &runtime.control,
            );
        }
    }

    for load in load_web_video_cmds.read() {
        if safety.emergency_triggered {
            warn!(
                target: "comply::media",
                name = %load.name,
                "Ignored LoadWebVideoCommand while emergency eject is active"
            );
            continue;
        }
        let generation = clock.bump_generation();
        runtime
            .audio_worker
            .send(DecoderCommand::Stop { generation });
        runtime
            .video_worker
            .send(VideoDecoderCommand::Stop { generation });
        if let Ok(mut player) = runtime.memory_player.lock() {
            player.stop(true);
        }
        if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
            *pending = None;
        }
        runtime.video_queue.flush();
        runtime.control.request_stop(0);

        let inferred = MediaKind::from_path(Path::new(&load.name));
        let kind = if inferred.is_video() {
            inferred
        } else {
            MediaKind::FlatVideo
        };
        session.path = Some(PathBuf::from(&load.name));
        session.kind = kind;
        session.last_error = None;
        *cue_timeline = CueTimeline::default();
        clock.set_position_secs(0.0);
        clock.set_duration_secs(None);
        clock.set_decoder_eof(false);
        clock.set_state(PlaybackState::Loading);

        #[cfg(target_arch = "wasm32")]
        {
            if let (Some(v_engine), Some(a_engine)) =
                (web_video_engine.as_deref_mut(), web_audio.as_deref_mut())
            {
                v_engine.load(
                    load.object_url.clone(),
                    load.autoplay,
                    generation,
                    &clock,
                    a_engine,
                    &mut web_video_state,
                );
            } else {
                clock.set_state(PlaybackState::Error);
                session.last_error =
                    Some("Browser HtmlVideoElement runtime unavailable.".to_string());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (&load.object_url, load.autoplay);
            web_video_state.active = true;
            web_video_state.generation = generation;
            web_video_state.width = 0;
            web_video_state.height = 0;
            web_video_state.border_rgba_16x16 = None;
        }
    }

    // Processed after load commands so manual sidecar attachments on the same frame persist cleanly.
    for sidecar_cmd in load_sidecar_cmds.read() {
        if sidecar_cmd.files.is_empty() {
            continue;
        }
        match CueTimeline::from_memory_files(&sidecar_cmd.files) {
            Ok(tl) => {
                info!(
                    target: "comply::media",
                    cues = tl.cues.len(),
                    kind = ?tl.kind,
                    "Applied manually attached in-memory sidecar timeline"
                );
                *cue_timeline = tl;
            }
            Err(err) => {
                warn!(
                    target: "comply::media",
                    error = %err,
                    "Failed parsing attached in-memory sidecar"
                );
                session.last_error = Some(err);
            }
        }
    }

    for cmd in transport_cmds.read() {
        match *cmd {
            MediaTransportCommand::Play => {
                #[cfg(target_arch = "wasm32")]
                if let Some(engine) = web_audio.as_deref_mut() {
                    engine.unlock_on_user_gesture();
                }
                if !safety.emergency_triggered
                    && (session.path.is_some() || session.kind != MediaKind::None)
                {
                    #[cfg(target_arch = "wasm32")]
                    let handled_web_video = web_video_engine
                        .as_deref_mut()
                        .zip(web_audio.as_deref_mut())
                        .is_some_and(|(v, a)| {
                            if v.is_active() {
                                v.play(&clock, a);
                                true
                            } else {
                                false
                            }
                        });
                    #[cfg(not(target_arch = "wasm32"))]
                    let handled_web_video = false;
                    if !handled_web_video {
                        runtime.control.request_play(PLAY_FADE_IN_MS);
                    }
                }
            }
            MediaTransportCommand::Pause => {
                #[cfg(target_arch = "wasm32")]
                let handled_web_video = web_video_engine.as_deref_mut().is_some_and(|v| {
                    if v.is_active() {
                        v.pause(&clock);
                        true
                    } else {
                        false
                    }
                });
                #[cfg(not(target_arch = "wasm32"))]
                let handled_web_video = false;
                if !handled_web_video {
                    runtime.control.request_pause(STOP_FADE_OUT_MS);
                }
            }
            MediaTransportCommand::TogglePlayPause => match clock.state() {
                PlaybackState::Playing => {
                    #[cfg(target_arch = "wasm32")]
                    let handled_web_video = web_video_engine.as_deref_mut().is_some_and(|v| {
                        if v.is_active() {
                            v.pause(&clock);
                            true
                        } else {
                            false
                        }
                    });
                    #[cfg(not(target_arch = "wasm32"))]
                    let handled_web_video = false;
                    if !handled_web_video {
                        runtime.control.request_pause(STOP_FADE_OUT_MS);
                    }
                }
                PlaybackState::Paused
                    if !safety.emergency_triggered
                        && (session.path.is_some() || session.kind != MediaKind::None) =>
                {
                    #[cfg(target_arch = "wasm32")]
                    let handled_web_video = web_video_engine
                        .as_deref_mut()
                        .zip(web_audio.as_deref_mut())
                        .is_some_and(|(v, a)| {
                            if v.is_active() {
                                v.play(&clock, a);
                                true
                            } else {
                                false
                            }
                        });
                    #[cfg(not(target_arch = "wasm32"))]
                    let handled_web_video = false;
                    if !handled_web_video {
                        runtime.control.request_play(PLAY_FADE_IN_MS);
                    }
                }
                _ => {}
            },
            MediaTransportCommand::SeekSecs(target_secs) => {
                if !safety.emergency_triggered
                    && target_secs.is_finite()
                    && (session.path.is_some() || session.kind != MediaKind::None)
                {
                    let clamped = match clock.duration_secs() {
                        Some(dur) => target_secs.clamp(0.0, dur),
                        None => target_secs.max(0.0),
                    };
                    #[cfg(target_arch = "wasm32")]
                    if let Some(v_engine) = web_video_engine.as_deref_mut()
                        && v_engine.is_active()
                    {
                        v_engine.seek_secs(clamped, &clock);
                        continue;
                    }
                    let generation = clock.bump_generation();
                    runtime.video_queue.flush();
                    let handled_by_memory = runtime
                        .memory_player
                        .lock()
                        .map(|mut player| {
                            if player.is_active() {
                                player.seek_secs(clamped, generation, &clock, &runtime.control);
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if !handled_by_memory {
                        if session.kind.is_video() {
                            runtime.video_worker.send(VideoDecoderCommand::Seek {
                                target_secs: clamped,
                                generation,
                            });
                        } else {
                            runtime.audio_worker.send(DecoderCommand::Seek {
                                target_secs: clamped,
                                generation,
                            });
                        }
                    }
                }
            }
            MediaTransportCommand::Stop { fade_ms } => {
                let generation = clock.bump_generation();
                runtime
                    .audio_worker
                    .send(DecoderCommand::Stop { generation });
                runtime
                    .video_worker
                    .send(VideoDecoderCommand::Stop { generation });
                if let Ok(mut player) = runtime.memory_player.lock() {
                    player.stop(false);
                }
                if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
                    *pending = None;
                }
                web_video_state.reset();
                #[cfg(target_arch = "wasm32")]
                if let Some(v_engine) = web_video_engine.as_deref_mut() {
                    v_engine.stop_and_revoke(fade_ms, false, &clock, &mut web_video_state);
                }
                runtime.video_queue.flush();
                runtime.control.request_stop(fade_ms);
            }
            MediaTransportCommand::Unload => {
                #[cfg(target_arch = "wasm32")]
                if let Some(engine) = web_audio.as_deref_mut() {
                    engine.unlock_on_user_gesture();
                }
                let generation = clock.bump_generation();
                runtime
                    .audio_worker
                    .send(DecoderCommand::Stop { generation });
                runtime
                    .video_worker
                    .send(VideoDecoderCommand::Stop { generation });
                if let Ok(mut player) = runtime.memory_player.lock() {
                    player.stop(true);
                }
                if let Ok(mut pending) = runtime.pending_decoded_audio.lock() {
                    *pending = None;
                }
                web_video_state.reset();
                #[cfg(target_arch = "wasm32")]
                if let Some(v_engine) = web_video_engine.as_deref_mut() {
                    v_engine.stop_and_revoke(0, false, &clock, &mut web_video_state);
                }
                runtime.video_queue.flush();
                runtime.control.request_stop(0);
                clock.reset_idle();
                session.path = None;
                session.kind = MediaKind::None;
                session.last_error = None;
                *cue_timeline = CueTimeline::default();
            }
            MediaTransportCommand::SetVolume(vol) => {
                clock.set_user_gain(vol);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn poll_decoder_status_and_eof(
    clock: Res<MediaClock>,
    runtime: Res<MediaEngineRuntime>,
    mut session: ResMut<MediaSessionHandle>,
    mut backend_info: ResMut<ActiveVideoBackendInfo>,
    mut web_video_state: ResMut<WebVideoFrameState>,
    mut ended_writer: MessageWriter<MediaPlaybackEndedEvent>,
    mut last_state: Local<PlaybackState>,
    #[cfg(target_arch = "wasm32")] mut web_audio: Option<
        bevy::ecs::system::NonSendMut<web_audio::WebAudioOutputEngine>,
    >,
    #[cfg(target_arch = "wasm32")] mut web_video_engine: Option<
        bevy::ecs::system::NonSendMut<web_video::WebVideoEngine>,
    >,
) {
    #[cfg(target_arch = "wasm32")]
    if let (Some(v_engine), Some(a_engine)) =
        (web_video_engine.as_deref_mut(), web_audio.as_deref_mut())
    {
        if let Some(err) = v_engine.tick(&clock, &runtime.control, a_engine, &mut web_video_state) {
            session.last_error = Some(err);
        }
    }

    let _ = &mut web_video_state;

    if let Ok(mut pending) = runtime.pending_decoded_audio.lock()
        && let Some(decoded) = pending.take()
        && decoded.generation == clock.generation()
    {
        match decoded.result {
            Ok(pcm) => {
                if let Ok(mut player) = runtime.memory_player.lock() {
                    player.load_stereo_48k(
                        pcm,
                        decoded.autoplay,
                        decoded.generation,
                        &clock,
                        &runtime.control,
                    );
                }
            }
            Err(err) => {
                clock.set_state(PlaybackState::Error);
                session.last_error = Some(err);
            }
        }
    }

    if let Ok(mut player) = runtime.memory_player.lock() {
        player.pump(&clock);
    }

    if let Some(err) = runtime
        .audio_worker
        .take_last_error()
        .or_else(|| runtime.video_worker.take_last_error())
    {
        session.last_error = Some(err);
    }

    let current_backend = if web_video_state.active {
        Some("Browser HtmlVideoElement (Hardware GPU)".to_string())
    } else {
        runtime.video_worker.active_backend_name()
    };
    if backend_info.active_backend != current_backend {
        backend_info.active_backend = current_backend;
    }

    let current = clock.state();
    if current == PlaybackState::Ended && *last_state != PlaybackState::Ended {
        info!(target: "comply::media", "Media playback reached EOF");
        ended_writer.write(MediaPlaybackEndedEvent);
    }
    *last_state = current;
}

#[cfg(test)]
mod tests {
    use super::*;
    use comply_safety::{ComplySafetyPlugin, ProfilePath};

    #[test]
    fn safety_eject_immediately_triggers_audio_fade_and_blocks_playback() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyMediaPlugin::headless()));

        app.update();

        // Simulate playing state & safety volume cap sync.
        app.world_mut()
            .write_message(MediaTransportCommand::SetVolume(1.0));
        app.update();
        let cap = app.world().resource::<SafetyConfig>().master_volume_cap;
        assert!((app.world().resource::<MediaClock>().effective_target_gain() - cap).abs() < 1e-6);

        // Emit AudioSafetyFadeCommand (as SafetyWatchdogPlugin does on safeword).
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.world_mut().write_message(AudioSafetyFadeCommand {
            fade_duration_ms: 150,
        });
        app.update();

        // Drive headless processor so it executes the fade command.
        let mut buf = [0.0_f32; 64];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut buf);

        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Stopped
        );
    }

    #[test]
    fn unload_clears_session_sidecar_clock_and_blocks_spurious_play_or_eof() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyMediaPlugin::headless()));
        app.update();

        {
            let mut session = app.world_mut().resource_mut::<MediaSessionHandle>();
            session.path = Some(PathBuf::from("stale_video_vr180_sbs.mp4"));
            session.kind = MediaKind::Vr180Sbs;
            let mut tl = app.world_mut().resource_mut::<CueTimeline>();
            tl.kind = SidecarKind::ComplyToml;
            let clock = app.world().resource::<MediaClock>();
            clock.set_duration_secs(Some(320.0));
            clock.set_position_secs(45.0);
            clock.set_decoder_eof(true);
            clock.set_state(PlaybackState::Paused);
        }

        app.world_mut().write_message(MediaTransportCommand::Unload);
        app.update();

        {
            let session = app.world().resource::<MediaSessionHandle>();
            assert_eq!(session.path, None);
            assert_eq!(session.kind, MediaKind::None);
            assert_eq!(session.last_error, None);
            assert_eq!(
                app.world().resource::<CueTimeline>().kind,
                SidecarKind::None
            );
            let clock = app.world().resource::<MediaClock>();
            assert_eq!(clock.duration_secs(), None);
            assert_eq!(clock.position_secs(), 0.0);
            assert!(!clock.decoder_eof());
            assert_eq!(clock.state(), PlaybackState::Stopped);
        }

        // Play sent with no loaded media stays safely idle and emits zero Ended events.
        app.world_mut().write_message(MediaTransportCommand::Play);
        app.update();
        let mut buf = [0.0_f32; 256];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut buf);
        app.update();
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Stopped
        );
        let ended_msgs: Vec<_> = app
            .world_mut()
            .resource_mut::<bevy::ecs::message::Messages<MediaPlaybackEndedEvent>>()
            .drain()
            .collect();
        assert!(ended_msgs.is_empty());
    }

    #[test]
    fn memory_pcm_plays_seeks_loads_sidecar_reaches_eof_and_unloads_cleanly() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyMediaPlugin::headless()));
        app.update();

        // 0.2s stereo 48kHz PCM + manual .srt sidecar submitted on the same frame.
        let frames = 9_600usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let amp = if i < frames / 2 { 0.35_f32 } else { 0.7_f32 };
            pcm.push(amp);
            pcm.push(amp);
        }

        app.world_mut().write_message(LoadMemoryPcmCommand {
            name: "browser_local.mp3".to_string(),
            pcm_48k_stereo: pcm,
            autoplay: true,
        });
        app.world_mut().write_message(LoadMemorySidecarCommand {
            files: vec![(
                "browser_local.srt".to_string(),
                "1\n00:00:00,000 --> 00:00:02,000\nLocal sidecar active.\n".to_string(),
            )],
        });
        app.update();

        assert_eq!(
            app.world().resource::<MediaSessionHandle>().kind,
            MediaKind::AudioOnly
        );
        assert_eq!(app.world().resource::<CueTimeline>().kind, SidecarKind::Srt);
        assert_eq!(app.world().resource::<CueTimeline>().cues.len(), 1);

        // Render first block via headless processor.
        let mut out = vec![0.0_f32; 2_400 * 2];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut out);
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Playing
        );
        assert!(out[out.len() - 1].abs() > 0.1);

        // Seek to 0.12s and confirm position updates and playback reaches EOF cleanly.
        app.world_mut()
            .write_message(MediaTransportCommand::SeekSecs(0.12));
        app.update();
        assert!((app.world().resource::<MediaClock>().position_secs() - 0.12).abs() < 1e-3);

        for _ in 0..6 {
            app.world_mut()
                .non_send_mut::<AudioOutputProcessor>()
                .render_stereo_48k(&mut out);
            app.update();
            if app.world().resource::<MediaClock>().state() == PlaybackState::Ended {
                break;
            }
        }
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Ended
        );
        let ended_msgs: Vec<_> = app
            .world_mut()
            .resource_mut::<bevy::ecs::message::Messages<MediaPlaybackEndedEvent>>()
            .drain()
            .collect();
        assert_eq!(ended_msgs.len(), 1);

        // Unload clears memory player, session, clock, and manual sidecar cleanly.
        app.world_mut().write_message(MediaTransportCommand::Unload);
        app.update();
        assert_eq!(app.world().resource::<MediaSessionHandle>().path, None);
        assert_eq!(
            app.world().resource::<CueTimeline>().kind,
            SidecarKind::None
        );
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Stopped
        );
    }

    #[test]
    fn memory_pcm_safety_eject_fades_within_150ms_and_stops_stream() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyMediaPlugin::headless()));
        app.update();

        let pcm = vec![0.6_f32; 48_000 * 2];
        app.world_mut().write_message(LoadMemoryPcmCommand {
            name: "session.wav".to_string(),
            pcm_48k_stereo: pcm,
            autoplay: true,
        });
        app.update();

        let mut warmup = vec![0.0_f32; 2_400 * 2];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut warmup);
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Playing
        );

        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.world_mut().write_message(AudioSafetyFadeCommand {
            fade_duration_ms: 150,
        });
        app.update();

        let mut fade_buf = vec![0.0_f32; 8_000 * 2];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut fade_buf);
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Stopped
        );
        assert!(fade_buf[fade_buf.len() - 1].abs() < 1e-6);
    }

    #[test]
    fn web_video_command_infers_vr_projections_and_resets_cleanly_on_unload_and_safeword() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .add_plugins((ComplySafetyPlugin, ComplyMediaPlugin::headless()));
        app.update();

        app.world_mut().write_message(LoadWebVideoCommand {
            name: "deep_session_180_SBS.mp4".to_string(),
            object_url: "blob:http://localhost/demo-1".to_string(),
            autoplay: true,
        });
        app.update();

        assert_eq!(
            app.world().resource::<MediaSessionHandle>().kind,
            MediaKind::Vr180Sbs
        );
        assert!(app.world().resource::<WebVideoFrameState>().active);

        app.world_mut().write_message(MediaTransportCommand::Unload);
        app.update();
        assert!(!app.world().resource::<WebVideoFrameState>().active);
        assert_eq!(
            app.world().resource::<MediaSessionHandle>().kind,
            MediaKind::None
        );
        assert_eq!(app.world().resource::<MediaSessionHandle>().path, None);

        // Reload 360 TB clip and verify AudioSafetyFadeCommand clears WebVideoFrameState.
        app.world_mut().write_message(LoadWebVideoCommand {
            name: "chamber_360_TB.webm".to_string(),
            object_url: "blob:http://localhost/demo-2".to_string(),
            autoplay: true,
        });
        app.update();
        assert_eq!(
            app.world().resource::<MediaSessionHandle>().kind,
            MediaKind::Vr360Tb
        );
        assert!(app.world().resource::<WebVideoFrameState>().active);

        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .emergency_triggered = true;
        app.world_mut().write_message(AudioSafetyFadeCommand {
            fade_duration_ms: 150,
        });
        app.update();

        let mut fade_buf = [0.0_f32; 64];
        app.world_mut()
            .non_send_mut::<AudioOutputProcessor>()
            .render_stereo_48k(&mut fade_buf);
        assert!(!app.world().resource::<WebVideoFrameState>().active);
        assert_eq!(
            app.world().resource::<MediaClock>().state(),
            PlaybackState::Stopped
        );
    }
}
