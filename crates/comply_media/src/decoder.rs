use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use std::time::Duration;

use ringbuf::HeapProd;
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use ringbuf::HeapRb;
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use ringbuf::traits::{Observer, Producer, Split};
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use tracing::{error, info, warn};

use crate::audio_output::AudioCallbackControl;
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use crate::audio_output::PLAY_FADE_IN_MS;
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use crate::clock::PlaybackState;
use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, MediaClock};
#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
use crate::resampler::StereoResampler;

/// Capacity of the decoder -> audio callback PCM ring buffer (2 seconds of 48 kHz stereo f32).
pub const PCM_RING_CAPACITY_SAMPLES: usize =
    (INTERNAL_SAMPLE_RATE as usize) * INTERNAL_CHANNELS * 2;

/// Commands dispatched from Bevy systems to the background audio decoder thread.
#[derive(Debug, Clone)]
pub enum DecoderCommand {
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

/// Thread handle and command sender for the background audio decoder worker.
pub struct AudioDecoderWorker {
    #[cfg(not(target_arch = "wasm32"))]
    tx: mpsc::Sender<DecoderCommand>,
    last_error: Arc<Mutex<Option<String>>>,
    #[cfg(not(target_arch = "wasm32"))]
    join_handle: Option<JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    clock: MediaClock,
}

impl AudioDecoderWorker {
    pub fn spawn(
        pcm_producer: HeapProd<f32>,
        clock: MediaClock,
        control: Arc<AudioCallbackControl>,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = mpsc::channel::<DecoderCommand>();
            let last_error = Arc::new(Mutex::new(None));
            let worker_error = Arc::clone(&last_error);

            let join_handle = thread::Builder::new()
                .name("comply-audio-decoder".into())
                .spawn(move || {
                    decoder_thread_loop(rx, pcm_producer, clock, control, worker_error);
                })
                .ok();

            Self {
                tx,
                last_error,
                join_handle,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (pcm_producer, control);
            Self {
                last_error: Arc::new(Mutex::new(None)),
                clock,
            }
        }
    }

    pub fn send(&self, cmd: DecoderCommand) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.tx.send(cmd);
        }
        #[cfg(target_arch = "wasm32")]
        {
            match cmd {
                DecoderCommand::Load { generation, .. }
                    if generation == self.clock.generation() =>
                {
                    self.clock.set_state(crate::clock::PlaybackState::Error);
                    if let Ok(mut g) = self.last_error.lock() {
                        *g = Some(
                            "Web Open-Ended Mode active: local file audio playback is enabled in FEAT-48."
                                .to_string(),
                        );
                    }
                }
                DecoderCommand::Stop { generation } if generation == self.clock.generation() => {
                    self.clock.set_decoder_eof(false);
                }
                _ => {}
            }
        }
    }

    pub fn take_last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|mut g| g.take())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for AudioDecoderWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(DecoderCommand::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
struct ActiveSymphoniaTrack {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    sample_rate: u32,
    time_base: Option<symphonia::core::units::TimeBase>,
    generation: u64,
    resampler: StereoResampler,
    sample_buf: Option<symphonia::core::audio::SampleBuffer<f32>>,
    resampled_scratch: Vec<f32>,
    eof: bool,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
fn open_symphonia_track(
    path: &PathBuf,
    generation: u64,
) -> Result<(ActiveSymphoniaTrack, Option<f64>), String> {
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path)
        .map_err(|err| format!("Failed to open '{}': {err}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|err| {
            format!(
                "Unsupported or invalid audio container '{}': {err}",
                path.display()
            )
        })?;

    let format = probed.format;
    let track = format
        .default_track()
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        })
        .ok_or_else(|| format!("No decodable audio track found in '{}'", path.display()))?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let sample_rate = codec_params.sample_rate.unwrap_or(INTERNAL_SAMPLE_RATE);
    let time_base = codec_params.time_base;
    let duration_secs = codec_params
        .n_frames
        .map(|frames| frames as f64 / sample_rate.max(1) as f64);

    let decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| {
            format!(
                "Failed to initialize audio codec for '{}': {err}",
                path.display()
            )
        })?;

    let active = ActiveSymphoniaTrack {
        format,
        decoder,
        track_id,
        sample_rate,
        time_base,
        generation,
        resampler: StereoResampler::new(sample_rate, INTERNAL_SAMPLE_RATE),
        sample_buf: None,
        resampled_scratch: Vec::with_capacity(8192),
        eof: false,
    };

    Ok((active, duration_secs))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "audio-symphonia"))]
fn decoder_thread_loop(
    rx: mpsc::Receiver<DecoderCommand>,
    mut pcm_producer: HeapProd<f32>,
    clock: MediaClock,
    control: Arc<AudioCallbackControl>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{SeekMode, SeekTo};
    use symphonia::core::units::Time as SymphoniaTime;

    let mut active: Option<ActiveSymphoniaTrack> = None;

    loop {
        // Block when idle or at EOF; poll non-blocking while actively decoding.
        let cmd = if active.as_ref().is_none_or(|t| t.eof) {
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
                DecoderCommand::Shutdown => break,
                DecoderCommand::Stop { generation } => {
                    if active.as_ref().is_some_and(|t| {
                        t.generation <= generation || t.generation != clock.generation()
                    }) {
                        active = None;
                    }
                    if generation == clock.generation() {
                        clock.set_decoder_eof(false);
                    }
                    continue;
                }
                DecoderCommand::Load {
                    path,
                    autoplay,
                    generation,
                } => {
                    if generation != clock.generation() {
                        continue;
                    }
                    clock.set_state(PlaybackState::Loading);

                    match open_symphonia_track(&path, generation) {
                        Ok((track, duration_secs)) => {
                            if generation != clock.generation() {
                                continue;
                            }
                            clock.set_decoder_eof(false);
                            clock.set_position_secs(0.0);
                            clock.set_duration_secs(duration_secs);
                            let (new_prod, new_cons) =
                                HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
                            pcm_producer = new_prod;
                            control.swap_pcm_consumer(new_cons);
                            info!(
                                target: "comply::media",
                                path = %path.display(),
                                src_rate = track.sample_rate,
                                ?duration_secs,
                                autoplay,
                                "Opened audio track via Symphonia"
                            );
                            active = Some(track);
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
                            error!(target: "comply::media", error = %err, "Audio load failed");
                            active = None;
                            clock.set_state(PlaybackState::Error);
                            if let Ok(mut guard) = last_error.lock() {
                                *guard = Some(err);
                            }
                        }
                    }
                    continue;
                }
                DecoderCommand::Seek {
                    target_secs,
                    generation,
                } => {
                    if generation != clock.generation() {
                        continue;
                    }
                    let Some(track) = active.as_mut() else {
                        continue;
                    };
                    let clamped = target_secs.max(0.0);
                    let target_time = SymphoniaTime::from(clamped);
                    match track.format.seek(
                        SeekMode::Accurate,
                        SeekTo::Time {
                            time: target_time,
                            track_id: Some(track.track_id),
                        },
                    ) {
                        Ok(seeked_to) => {
                            track.decoder.reset();
                            track.resampler.reset();
                            track.generation = generation;
                            track.eof = false;
                            let actual_secs = if let Some(tb) = track.time_base {
                                let t = tb.calc_time(seeked_to.actual_ts);
                                (t.seconds as f64 + t.frac).max(0.0)
                            } else {
                                seeked_to.actual_ts as f64 / track.sample_rate.max(1) as f64
                            };
                            clock.set_decoder_eof(false);
                            clock.set_position_secs(actual_secs);
                            let (new_prod, new_cons) =
                                HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
                            pcm_producer = new_prod;
                            control.swap_pcm_consumer(new_cons);
                            info!(
                                target: "comply::media",
                                requested_secs = clamped,
                                actual_secs,
                                "Audio seek completed"
                            );
                        }
                        Err(err) => {
                            warn!(target: "comply::media", error = %err, "Audio seek failed");
                        }
                    }
                    continue;
                }
            }
        }

        // Decode next packet into PCM ring buffer if space is available.
        let Some(track) = active.as_mut() else {
            continue;
        };

        if pcm_producer.vacant_len() < 4096 * INTERNAL_CHANNELS {
            thread::sleep(Duration::from_millis(2));
            continue;
        }

        let packet = match track.format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                track.eof = true;
                clock.set_decoder_eof(true);
                continue;
            }
            Err(SymphoniaError::ResetRequired) => {
                track.decoder.reset();
                continue;
            }
            Err(err) => {
                warn!(target: "comply::media", error = %err, "Packet read error; marking EOF");
                track.eof = true;
                clock.set_decoder_eof(true);
                continue;
            }
        };

        if packet.track_id() != track.track_id {
            continue;
        }

        match track.decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let channels = spec.channels.count().max(1);
                if spec.rate != track.sample_rate {
                    track.sample_rate = spec.rate;
                    track.resampler.reconfigure(spec.rate, INTERNAL_SAMPLE_RATE);
                }

                let need_new_buf = track
                    .sample_buf
                    .as_ref()
                    .is_none_or(|b| b.capacity() < decoded.capacity() * channels);
                if need_new_buf {
                    track.sample_buf = Some(symphonia::core::audio::SampleBuffer::<f32>::new(
                        decoded.capacity() as u64,
                        spec,
                    ));
                }

                if let Some(sample_buf) = track.sample_buf.as_mut() {
                    sample_buf.copy_interleaved_ref(decoded);
                    track.resampled_scratch.clear();
                    track.resampler.process_interleaved(
                        sample_buf.samples(),
                        channels,
                        &mut track.resampled_scratch,
                    );

                    // Push decoded 48 kHz stereo PCM into lock-free ring buffer.
                    let mut offset = 0;
                    let total = track.resampled_scratch.len();
                    let expected_gen = clock.generation();
                    while offset < total {
                        if clock.generation() != expected_gen {
                            break;
                        }
                        let pushed = pcm_producer.push_slice(&track.resampled_scratch[offset..]);
                        offset += pushed;
                        if offset < total {
                            thread::sleep(Duration::from_millis(2));
                        }
                    }
                }
            }
            Err(SymphoniaError::DecodeError(msg)) => {
                warn!(target: "comply::media", msg, "Skipping corrupt audio packet");
            }
            Err(SymphoniaError::IoError(_)) => {
                track.eof = true;
                clock.set_decoder_eof(true);
            }
            Err(err) => {
                warn!(target: "comply::media", error = %err, "Audio decode error");
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "audio-symphonia")))]
fn decoder_thread_loop(
    rx: mpsc::Receiver<DecoderCommand>,
    _pcm_producer: HeapProd<f32>,
    clock: MediaClock,
    _control: Arc<AudioCallbackControl>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            DecoderCommand::Shutdown => break,
            DecoderCommand::Load { .. } => {
                clock.set_state(PlaybackState::Error);
                if let Ok(mut guard) = last_error.lock() {
                    *guard = Some("audio-symphonia feature is disabled".to_string());
                }
            }
            _ => {}
        }
    }
}

#[cfg(all(test, feature = "audio-symphonia"))]
mod tests {
    use super::*;
    use crate::audio_output::AudioOutputProcessor;
    use crate::dsp_tap::DspAudioTap;
    use ringbuf::HeapRb;
    use ringbuf::traits::{Consumer, Split};
    use std::io::Write;
    use tempfile::NamedTempFile;

    /// Writes a valid 16-bit PCM stereo WAV file with distinct Left (440 Hz) and Right (450 Hz) tones.
    fn write_test_binaural_wav(sample_rate: u32, duration_secs: f32) -> NamedTempFile {
        let num_frames = (sample_rate as f32 * duration_secs) as u32;
        let num_channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * num_channels as u32 * (bits_per_sample as u32 / 8);
        let block_align = num_channels * (bits_per_sample / 8);
        let data_size = num_frames * block_align as u32;
        let riff_size = 36 + data_size;

        let mut file = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile()
            .expect("create temp wav");

        file.write_all(b"RIFF").unwrap();
        file.write_all(&riff_size.to_le_bytes()).unwrap();
        file.write_all(b"WAVE").unwrap();
        file.write_all(b"fmt ").unwrap();
        file.write_all(&16_u32.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap(); // PCM
        file.write_all(&num_channels.to_le_bytes()).unwrap();
        file.write_all(&sample_rate.to_le_bytes()).unwrap();
        file.write_all(&byte_rate.to_le_bytes()).unwrap();
        file.write_all(&block_align.to_le_bytes()).unwrap();
        file.write_all(&bits_per_sample.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_size.to_le_bytes()).unwrap();

        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            let l = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5 * i16::MAX as f32) as i16;
            let r = ((2.0 * std::f32::consts::PI * 450.0 * t).sin() * 0.5 * i16::MAX as f32) as i16;
            file.write_all(&l.to_le_bytes()).unwrap();
            file.write_all(&r.to_le_bytes()).unwrap();
        }
        file.flush().unwrap();
        file
    }

    #[test]
    fn symphonia_worker_decodes_resamples_seeks_and_reaches_ended() {
        let wav = write_test_binaural_wav(44_100, 0.5);
        let pcm_rb = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES);
        let (pcm_prod, pcm_cons) = pcm_rb.split();
        let (tap_prod, dsp_tap) = DspAudioTap::create_pair();
        let mut tap_cons = dsp_tap.take_consumer().expect("tap consumer");

        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let worker = AudioDecoderWorker::spawn(pcm_prod, clock.clone(), control.clone());
        let mut processor =
            AudioOutputProcessor::new(pcm_cons, tap_prod, clock.clone(), control.clone());

        let generation = clock.bump_generation();
        worker.send(DecoderCommand::Load {
            path: wav.path().to_path_buf(),
            autoplay: true,
            generation,
        });

        // Wait for decoder to finish probing & buffering the 0.5s WAV.
        let mut waited_ms = 0;
        while clock.state() != PlaybackState::Playing && waited_ms < 2000 {
            thread::sleep(Duration::from_millis(10));
            waited_ms += 10;
            // Drive processor so it picks up request_play from worker.
            let mut probe = [0.0_f32; 2];
            processor.render_stereo_48k(&mut probe);
        }
        assert_eq!(clock.state(), PlaybackState::Playing);
        assert!(
            clock
                .duration_secs()
                .is_some_and(|d| (d - 0.5).abs() < 0.02)
        );

        // Render 0.6s in 10ms chunks until EOF transitions state to Ended.
        let mut chunk = vec![0.0_f32; 480 * 2];
        let mut non_zero_samples = 0usize;
        for _ in 0..80 {
            thread::sleep(Duration::from_millis(2));
            processor.render_stereo_48k(&mut chunk);
            non_zero_samples += chunk.iter().filter(|&&s| s.abs() > 1e-4).count();
            if clock.state() == PlaybackState::Ended {
                break;
            }
        }

        assert_eq!(clock.state(), PlaybackState::Ended);
        assert!(non_zero_samples > 10_000, "expected decoded audio samples");
        assert!(
            (clock.position_secs() - 0.5).abs() < 0.03,
            "expected final clock ~0.5s, got {}",
            clock.position_secs()
        );
        assert!(
            tap_cons.occupied_len() > 0,
            "expected mirrored PCM in dsp_tap"
        );
        let mut tap_sample = [0.0_f32; 2];
        assert_eq!(tap_cons.pop_slice(&mut tap_sample), 2);
    }
}
