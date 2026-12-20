use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::{HeapProd, HeapRb};

use crate::audio_output::{AudioCallbackControl, PLAY_FADE_IN_MS};
use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, MediaClock, PlaybackState};
use crate::decoder::PCM_RING_CAPACITY_SAMPLES;
use crate::resampler::StereoResampler;

/// Result posted asynchronously when a browser `AudioContext.decodeAudioData()` completes
/// for user-selected local audio bytes.
#[derive(Debug)]
pub struct DecodedMemoryAudio {
    pub generation: u64,
    pub autoplay: bool,
    pub result: Result<Vec<f32>, String>,
}

/// Converts planar mono or stereo channel slices from `source_sample_rate` into
/// interleaved 48 kHz stereo `f32` PCM ready for [`AudioOutputProcessor`].
pub fn interleave_and_resample_to_48k_stereo(
    left: &[f32],
    right: Option<&[f32]>,
    source_sample_rate: u32,
) -> Vec<f32> {
    let frames = match right {
        Some(r) => left.len().min(r.len()),
        None => left.len(),
    };
    if frames == 0 {
        return Vec::new();
    }

    let mut interleaved = Vec::with_capacity(frames * INTERNAL_CHANNELS);
    match right {
        Some(r) => {
            for i in 0..frames {
                interleaved.push(left[i]);
                interleaved.push(r[i]);
            }
        }
        None => {
            for &s in &left[..frames] {
                interleaved.push(s);
                interleaved.push(s);
            }
        }
    }

    if source_sample_rate == 0 || source_sample_rate == INTERNAL_SAMPLE_RATE {
        return interleaved;
    }

    let mut resampler = StereoResampler::new(source_sample_rate, INTERNAL_SAMPLE_RATE);
    let mut out = Vec::new();
    resampler.process_interleaved(&interleaved, INTERNAL_CHANNELS, &mut out);
    out.truncate(out.len() & !1);
    out
}

/// Decodes raw compressed audio bytes (`.mp3`, `.wav`, `.ogg`, `.flac`, `.m4a`, `.aac`) in-memory
/// using Symphonia when the `audio-symphonia` feature is enabled.
#[cfg(feature = "audio-symphonia")]
pub fn decode_audio_bytes_symphonia(
    bytes: Vec<u8>,
    filename_hint: &str,
) -> Result<Vec<f32>, String> {
    use std::io::Cursor;
    use std::path::Path;

    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let mut hint = Hint::new();
    if let Some(ext) = Path::new(filename_hint)
        .extension()
        .and_then(|e| e.to_str())
    {
        hint.with_extension(ext);
    }

    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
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
        .map_err(|err| format!("Unsupported or invalid audio '{filename_hint}': {err}"))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        })
        .ok_or_else(|| format!("No playable audio track found in '{filename_hint}'"))?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let initial_sr = codec_params.sample_rate.unwrap_or(INTERNAL_SAMPLE_RATE);

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| format!("Failed to initialize codec for '{filename_hint}': {err}"))?;

    let mut resampler = StereoResampler::new(initial_sr, INTERNAL_SAMPLE_RATE);
    let mut current_sr = initial_sr;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut out = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let channels = spec.channels.count().max(1);
                if spec.rate != current_sr {
                    current_sr = spec.rate;
                    resampler.reconfigure(spec.rate, INTERNAL_SAMPLE_RATE);
                }
                let need_new = sample_buf
                    .as_ref()
                    .is_none_or(|b| b.capacity() < decoded.capacity() * channels);
                if need_new {
                    sample_buf = Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
                }
                if let Some(buf) = sample_buf.as_mut() {
                    buf.copy_interleaved_ref(decoded);
                    resampler.process_interleaved(buf.samples(), channels, &mut out);
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if out.is_empty() {
        return Err(format!("No audio frames decoded from '{filename_hint}'"));
    }
    out.truncate(out.len() & !1);
    Ok(out)
}

/// Cross-platform in-memory 48 kHz stereo PCM streamer feeding [`AudioOutputProcessor`].
///
/// Shares the exact same `MediaClock`, `AudioCallbackControl`, `DspAudioTap`, `-6 dB` speech
/// ducking, echoed whispers, FEAT-45 low-pass muffling, and `<= 150ms` emergency safety fade
/// as disk-backed native decoding, with zero background threads or network requests.
#[derive(Default)]
pub struct InMemoryAudioPlayer {
    pcm_48k_stereo: Vec<f32>,
    cursor_sample: usize,
    generation: u64,
    active: bool,
    eof_marked: bool,
    pcm_producer: Option<HeapProd<f32>>,
}

impl InMemoryAudioPlayer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Loads interleaved 48 kHz stereo `f32` PCM into RAM and wires a fresh ring buffer into `control`.
    pub fn load_stereo_48k(
        &mut self,
        mut samples: Vec<f32>,
        autoplay: bool,
        generation: u64,
        clock: &MediaClock,
        control: &AudioCallbackControl,
    ) {
        samples.truncate(samples.len() & !1);
        let frames = samples.len() / INTERNAL_CHANNELS;
        let duration_secs = frames as f64 / INTERNAL_SAMPLE_RATE as f64;

        self.pcm_48k_stereo = samples;
        self.cursor_sample = 0;
        self.generation = generation;
        self.active = true;
        self.eof_marked = false;

        let (prod, cons) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        control.swap_pcm_consumer(cons);
        self.pcm_producer = Some(prod);

        clock.set_duration_secs((duration_secs > 0.0).then_some(duration_secs));
        clock.set_position_secs(0.0);
        clock.set_decoder_eof(false);

        self.pump(clock);

        if autoplay || control.is_play_requested() {
            let started = control.request_play_if_not_paused_or_emergency(PLAY_FADE_IN_MS);
            if !started && clock.state() == PlaybackState::Loading {
                clock.set_state(PlaybackState::Paused);
            }
        } else {
            clock.set_state(PlaybackState::Paused);
        }
    }

    /// Seeks immediately to `target_secs` and swaps a clean ring buffer starting at that frame.
    pub fn seek_secs(
        &mut self,
        target_secs: f64,
        generation: u64,
        clock: &MediaClock,
        control: &AudioCallbackControl,
    ) {
        if !self.active {
            return;
        }
        let total_frames = self.pcm_48k_stereo.len() / INTERNAL_CHANNELS;
        let clamped_secs = if target_secs.is_finite() {
            target_secs.max(0.0)
        } else {
            0.0
        };
        let target_frame =
            ((clamped_secs * INTERNAL_SAMPLE_RATE as f64).round() as usize).min(total_frames);

        self.cursor_sample = target_frame * INTERNAL_CHANNELS;
        self.generation = generation;
        self.eof_marked = false;

        let (prod, cons) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        control.swap_pcm_consumer(cons);
        self.pcm_producer = Some(prod);

        clock.set_decoder_eof(false);
        clock.set_position_secs(target_frame as f64 / INTERNAL_SAMPLE_RATE as f64);

        self.pump(clock);
    }

    /// Pushes as many whole stereo frames as fit into the ring buffer without blocking.
    pub fn pump(&mut self, clock: &MediaClock) {
        if !self.active || self.eof_marked || self.generation != clock.generation() {
            return;
        }
        let Some(prod) = self.pcm_producer.as_mut() else {
            return;
        };

        while self.cursor_sample < self.pcm_48k_stereo.len() {
            let vacant = prod.vacant_len() & !1;
            if vacant == 0 {
                break;
            }
            let remaining = self.pcm_48k_stereo.len() - self.cursor_sample;
            let to_push = vacant.min(remaining) & !1;
            if to_push == 0 {
                break;
            }
            let pushed = prod
                .push_slice(&self.pcm_48k_stereo[self.cursor_sample..self.cursor_sample + to_push]);
            self.cursor_sample += pushed;
            if pushed == 0 {
                break;
            }
        }

        if self.cursor_sample >= self.pcm_48k_stereo.len() {
            self.eof_marked = true;
            clock.set_decoder_eof(true);
        }
    }

    /// Halts pushing frames and optionally frees RAM-held PCM buffers (on `Unload`).
    pub fn stop(&mut self, clear_samples: bool) {
        self.active = false;
        self.eof_marked = false;
        self.pcm_producer = None;
        if clear_samples {
            self.pcm_48k_stereo.clear();
            self.pcm_48k_stereo.shrink_to_fit();
            self.cursor_sample = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::audio_output::AudioOutputProcessor;
    use crate::dsp_tap::DspAudioTap;

    #[test]
    fn interleaves_and_resamples_mono_and_stereo_to_48k() {
        let mono_48k = vec![0.25_f32, -0.5, 0.75];
        let out = interleave_and_resample_to_48k_stereo(&mono_48k, None, 48_000);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5, 0.75, 0.75]);

        let left_24k = vec![0.0_f32; 240];
        let right_24k = vec![0.5_f32; 240];
        let resampled = interleave_and_resample_to_48k_stereo(&left_24k, Some(&right_24k), 24_000);
        assert_eq!(resampled.len() % 2, 0);
        // ~480 stereo frames expected at 2x upsample.
        assert!((470..=490).contains(&(resampled.len() / 2)));
        assert!(resampled[10].abs() < 1e-4);
        assert!((resampled[11] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn memory_player_streams_seeks_reaches_eof_and_applies_safety_fade() {
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let (_dummy_prod, dummy_cons) = HeapRb::<f32>::new(64).split();
        let (tap_prod, _tap) = DspAudioTap::create_pair();
        let mut processor =
            AudioOutputProcessor::new(dummy_cons, tap_prod, clock.clone(), Arc::clone(&control));

        // 0.25s = 12,000 stereo frames at 48 kHz.
        let mut pcm = Vec::with_capacity(12_000 * 2);
        for i in 0..12_000 {
            let v = if i < 6_000 { 0.4_f32 } else { 0.8_f32 };
            pcm.push(v);
            pcm.push(-v);
        }

        let mut player = InMemoryAudioPlayer::new();
        let gen1 = clock.bump_generation();
        player.load_stereo_48k(pcm, true, gen1, &clock, &control);
        assert!(player.is_active());
        assert!((clock.duration_secs().unwrap() - 0.25).abs() < 1e-3);

        // Render 0.05s (2,400 frames) and verify non-silent audio passes through.
        let mut render_buf = vec![0.0_f32; 2_400 * 2];
        processor.render_stereo_48k(&mut render_buf);
        assert_eq!(clock.state(), PlaybackState::Playing);
        assert!(render_buf[4_798].abs() > 0.1);

        // Seek to second half (0.15s) -> later frames (~0.8 * cap) appear cleanly.
        let gen2 = clock.bump_generation();
        player.seek_secs(0.15, gen2, &clock, &control);
        assert!((clock.position_secs() - 0.15).abs() < 1e-3);
        processor.render_stereo_48k(&mut render_buf);
        assert!(render_buf[4_700].abs() > 0.5);

        // Drain remainder to reach natural EOF.
        for _ in 0..8 {
            player.pump(&clock);
            processor.render_stereo_48k(&mut render_buf);
            if clock.state() == PlaybackState::Ended {
                break;
            }
        }
        assert_eq!(clock.state(), PlaybackState::Ended);

        // Reload and verify <= 150ms emergency safety fade ramps to silence cleanly.
        let long_pcm = vec![0.6_f32; 48_000 * 2];
        let gen3 = clock.bump_generation();
        player.load_stereo_48k(long_pcm, true, gen3, &clock, &control);
        let mut ramp_buf = vec![0.0_f32; 4_800 * 2]; // 100ms warmup
        processor.render_stereo_48k(&mut ramp_buf);

        control.request_emergency_fade(150);
        player.stop(false);
        let mut fade_buf = vec![0.0_f32; 8_000 * 2]; // > 150ms at 48 kHz
        processor.render_stereo_48k(&mut fade_buf);
        assert_eq!(clock.state(), PlaybackState::Stopped);
        assert!(fade_buf[fade_buf.len() - 1].abs() < 1e-6);
    }
}
