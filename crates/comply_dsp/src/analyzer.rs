use std::f32::consts::PI;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::telemetry::{AudioTelemetry, WAVEFORM_POINTS};

/// FFT window length in frames (`1024` samples at `48 kHz` -> `46.875 Hz` bin width).
pub const FFT_SIZE: usize = 1024;

/// Hop size between consecutive FFT analyses (`512` frames -> 50% overlap, ~93.75 Hz update rate).
pub const HOP_SIZE: usize = 512;

/// Rolling long-term energy envelope time constant (seconds).
pub const LONG_TERM_ENVELOPE_SECS: f32 = 30.0;

// Speech Voice Activity Detection (VAD) hysteresis parameters.
const VAD_ATTACK_ENERGY: f32 = 0.04;
const VAD_ATTACK_RATIO: f32 = 0.38;
const VAD_ATTACK_HOPS: u32 = 2;

const VAD_RELEASE_ENERGY: f32 = 0.02;
const VAD_RELEASE_RATIO: f32 = 0.22;
const VAD_RELEASE_HOPS: u32 = 8;

/// Real-time 1024-sample Hann-windowed FFT spectrum, speech VAD, stereo balance,
/// rolling 30s envelope, and 128-point stereo waveform analyzer.
pub struct AudioSpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    hann_window: [f32; FFT_SIZE],
    fft_norm_sq: f32,
    env_alpha: f32,
    bin_hz: f32,
    fft_input: Vec<f32>,
    fft_spectrum: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,

    // Rolling 1024-frame stereo history.
    left_buf: [f32; FFT_SIZE],
    right_buf: [f32; FFT_SIZE],
    samples_since_hop: usize,

    // Stateful detectors.
    voice_active: bool,
    vad_attack_count: u32,
    vad_release_count: u32,
    long_term_energy: f32,
    sequence: u64,
}

impl AudioSpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let fft_input = fft.make_input_vec();
        let fft_spectrum = fft.make_output_vec();
        let fft_scratch = fft.make_scratch_vec();

        let mut hann_window = [0.0_f32; FFT_SIZE];
        let mut window_sum = 0.0_f32;
        for (i, w) in hann_window.iter_mut().enumerate() {
            let val = 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos());
            *w = val;
            window_sum += val;
        }
        // Coherent gain normalization: a 1.0-amplitude sine wave yields magnitude ~1.0.
        let fft_norm_scale = 2.0 / window_sum.max(1e-6);
        let sr = sample_rate.max(1) as f32;
        let hop_secs = HOP_SIZE as f32 / sr;

        Self {
            fft,
            hann_window,
            fft_norm_sq: fft_norm_scale * fft_norm_scale,
            env_alpha: 1.0 - (-hop_secs / LONG_TERM_ENVELOPE_SECS).exp(),
            bin_hz: sr / FFT_SIZE as f32,
            fft_input,
            fft_spectrum,
            fft_scratch,
            left_buf: [0.0; FFT_SIZE],
            right_buf: [0.0; FFT_SIZE],
            samples_since_hop: 0,
            voice_active: false,
            vad_attack_count: 0,
            vad_release_count: 0,
            long_term_energy: 0.0,
            sequence: 0,
        }
    }

    /// Feeds interleaved stereo `[L, R, L, R, ...]` samples into the rolling window.
    /// Returns the most recent [`AudioTelemetry`] snapshot whenever at least one `HOP_SIZE`
    /// boundary was crossed.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) -> Option<AudioTelemetry> {
        let mut latest = None;

        for frame in samples.chunks_exact(2) {
            // Shift left by 1 frame? Avoid per-sample shift by buffering into the tail of a
            // 1024-sample window in batches below; here we handle arbitrary slice sizes cleanly.
            self.left_buf.copy_within(1.., 0);
            self.right_buf.copy_within(1.., 0);
            self.left_buf[FFT_SIZE - 1] = if frame[0].is_finite() { frame[0] } else { 0.0 };
            self.right_buf[FFT_SIZE - 1] = if frame[1].is_finite() { frame[1] } else { 0.0 };
            self.samples_since_hop += 1;

            if self.samples_since_hop >= HOP_SIZE {
                self.samples_since_hop = 0;
                latest = Some(self.analyze_current_window());
            }
        }

        latest
    }

    /// Faster batch ingestion for blocks of interleaved stereo frames (avoids per-sample shifts).
    pub fn push_interleaved_stereo_batch(
        &mut self,
        samples: &[f32],
        mut on_frame: impl FnMut(AudioTelemetry),
    ) {
        let total_frames = samples.len() / 2;
        let mut cursor = 0;

        while cursor < total_frames {
            let needed = HOP_SIZE - self.samples_since_hop;
            let take = needed.min(total_frames - cursor);

            if take >= FFT_SIZE {
                let start = cursor + take - FFT_SIZE;
                for i in 0..FFT_SIZE {
                    let l = samples[(start + i) * 2];
                    let r = samples[(start + i) * 2 + 1];
                    self.left_buf[i] = if l.is_finite() { l } else { 0.0 };
                    self.right_buf[i] = if r.is_finite() { r } else { 0.0 };
                }
            } else {
                self.left_buf.copy_within(take.., 0);
                self.right_buf.copy_within(take.., 0);
                let dst_start = FFT_SIZE - take;
                for i in 0..take {
                    let l = samples[(cursor + i) * 2];
                    let r = samples[(cursor + i) * 2 + 1];
                    self.left_buf[dst_start + i] = if l.is_finite() { l } else { 0.0 };
                    self.right_buf[dst_start + i] = if r.is_finite() { r } else { 0.0 };
                }
            }

            cursor += take;
            self.samples_since_hop += take;

            if self.samples_since_hop >= HOP_SIZE {
                self.samples_since_hop = 0;
                on_frame(self.analyze_current_window());
            }
        }
    }

    fn analyze_current_window(&mut self) -> AudioTelemetry {
        // 1. Stereo RMS, pan balance, phase correlation, and windowed mono FFT input.
        let mut sum_l_sq = 0.0_f64;
        let mut sum_r_sq = 0.0_f64;
        let mut sum_lr = 0.0_f64;

        for i in 0..FFT_SIZE {
            let l = self.left_buf[i];
            let r = self.right_buf[i];
            sum_l_sq += (l as f64) * (l as f64);
            sum_r_sq += (r as f64) * (r as f64);
            sum_lr += (l as f64) * (r as f64);
            let mono = 0.5 * (l + r);
            self.fft_input[i] = mono * self.hann_window[i];
        }

        let rms_l = (sum_l_sq / FFT_SIZE as f64).sqrt() as f32;
        let rms_r = (sum_r_sq / FFT_SIZE as f64).sqrt() as f32;
        let rms_total =
            (((sum_l_sq + sum_r_sq) / (2.0 * FFT_SIZE as f64)).sqrt() as f32).clamp(0.0, 1.0);

        let pan_denom = rms_l + rms_r;
        let stereo_pan = if pan_denom > 1e-4 {
            ((rms_r - rms_l) / pan_denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };

        let corr_denom = (sum_l_sq * sum_r_sq).sqrt();
        let stereo_correlation = if corr_denom > 1e-8 {
            (sum_lr / corr_denom).clamp(-1.0, 1.0) as f32
        } else {
            0.0
        };

        // 2. Run 1024-point real-to-complex FFT.
        let _ = self.fft.process_with_scratch(
            &mut self.fft_input,
            &mut self.fft_spectrum,
            &mut self.fft_scratch,
        );

        // 3. Accumulate band power across specified frequency ranges (using norm_sqr to skip 512 sqrts).
        let bin_hz = self.bin_hz;
        let mut sub_bass_pow = 0.0_f32;
        let mut bass_pow = 0.0_f32;
        let mut vocal_pow = 0.0_f32;
        let mut highs_pow = 0.0_f32;
        let mut total_pow = 0.0_f32;

        // Skip DC bin 0.
        for (bin_idx, c) in self.fft_spectrum.iter().enumerate().skip(1) {
            let freq = bin_idx as f32 * bin_hz;
            if freq > 16_000.0 {
                break;
            }
            let pow = c.norm_sqr() * self.fft_norm_sq;

            if freq >= 20.0 {
                total_pow += pow;
            }
            if (20.0..80.0).contains(&freq) {
                sub_bass_pow += pow;
            } else if (80.0..150.0).contains(&freq) {
                bass_pow += pow;
            } else if (300.0..=3400.0).contains(&freq) {
                vocal_pow += pow;
            } else if freq >= 4000.0 {
                highs_pow += pow;
            }
        }

        let sub_bass = sub_bass_pow.sqrt().clamp(0.0, 1.0);
        let bass = bass_pow.sqrt().clamp(0.0, 1.0);
        let vocal_energy = vocal_pow.sqrt().clamp(0.0, 1.0);
        let highs = highs_pow.sqrt().clamp(0.0, 1.0);

        // 4. Hysteresis speech Voice Activity Detection (VAD).
        let vocal_ratio = if total_pow > 1e-8 {
            vocal_pow / total_pow
        } else {
            0.0
        };

        if !self.voice_active {
            if vocal_energy >= VAD_ATTACK_ENERGY && vocal_ratio >= VAD_ATTACK_RATIO {
                self.vad_attack_count += 1;
                if self.vad_attack_count >= VAD_ATTACK_HOPS {
                    self.voice_active = true;
                    self.vad_release_count = 0;
                }
            } else {
                self.vad_attack_count = 0;
            }
        } else if vocal_energy < VAD_RELEASE_ENERGY || vocal_ratio < VAD_RELEASE_RATIO {
            self.vad_release_count += 1;
            if self.vad_release_count >= VAD_RELEASE_HOPS {
                self.voice_active = false;
                self.vad_attack_count = 0;
            }
        } else {
            self.vad_release_count = 0;
        }

        // 5. Rolling 30-second energy envelope.
        self.long_term_energy = (self.long_term_energy
            + (rms_total - self.long_term_energy) * self.env_alpha)
            .clamp(0.0, 1.0);

        // 6. Downsample 1024-sample window evenly into 128-point stereo/mono waveform buffers.
        let stride = FFT_SIZE / WAVEFORM_POINTS;
        let mut waveform_left = [0.0_f32; WAVEFORM_POINTS];
        let mut waveform_right = [0.0_f32; WAVEFORM_POINTS];
        let mut waveform_samples = [0.0_f32; WAVEFORM_POINTS];
        for i in 0..WAVEFORM_POINTS {
            let src = i * stride;
            let l = self.left_buf[src];
            let r = self.right_buf[src];
            waveform_left[i] = l;
            waveform_right[i] = r;
            waveform_samples[i] = 0.5 * (l + r);
        }

        self.sequence += 1;

        AudioTelemetry {
            rms_total,
            sub_bass,
            bass,
            vocal_energy,
            highs,
            voice_active: self.voice_active,
            stereo_pan,
            stereo_correlation,
            long_term_energy: self.long_term_energy,
            waveform_left,
            waveform_right,
            waveform_samples,
            sequence: self.sequence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use comply_media::INTERNAL_SAMPLE_RATE;

    fn synth_stereo_sine(freq_hz: f32, amp_l: f32, amp_r: f32, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
            let s = (2.0 * PI * freq_hz * t).sin();
            out.push(s * amp_l);
            out.push(s * amp_r);
        }
        out
    }

    #[test]
    fn isolates_50hz_sub_bass_without_triggering_voice_vad() {
        let mut analyzer = AudioSpectrumAnalyzer::new(INTERNAL_SAMPLE_RATE);
        let pcm = synth_stereo_sine(50.0, 0.8, 0.8, FFT_SIZE * 4);
        let mut last = AudioTelemetry::default();
        analyzer.push_interleaved_stereo_batch(&pcm, |t| last = t);

        assert!(
            last.sub_bass > 0.60,
            "expected strong 50 Hz sub_bass, got {}",
            last.sub_bass
        );
        assert!(
            last.vocal_energy < 0.05,
            "expected minimal vocal bleed from 50 Hz, got {}",
            last.vocal_energy
        );
        assert!(
            last.highs < 0.05,
            "expected minimal highs bleed from 50 Hz, got {}",
            last.highs
        );
        assert!(!last.voice_active, "50 Hz tone must not trigger speech VAD");
        assert!(last.stereo_pan.abs() < 0.02);
        assert!(last.stereo_correlation > 0.99);
    }

    #[test]
    fn isolates_1khz_speech_tone_and_flags_voice_active() {
        let mut analyzer = AudioSpectrumAnalyzer::new(INTERNAL_SAMPLE_RATE);
        let pcm = synth_stereo_sine(1_000.0, 0.7, 0.7, FFT_SIZE * 4);
        let mut last = AudioTelemetry::default();
        analyzer.push_interleaved_stereo_batch(&pcm, |t| last = t);

        assert!(
            last.vocal_energy > 0.55,
            "expected strong 1 kHz vocal_energy, got {}",
            last.vocal_energy
        );
        assert!(last.sub_bass < 0.05);
        assert!(last.bass < 0.05);
        assert!(last.highs < 0.05);
        assert!(last.voice_active, "1 kHz speech-band tone must trigger VAD");

        // Feed silence past VAD release hysteresis -> voice_active drops back to false.
        let silence = vec![0.0_f32; FFT_SIZE * 8 * 2];
        analyzer.push_interleaved_stereo_batch(&silence, |t| last = t);
        assert!(!last.voice_active, "silence should release VAD cleanly");
    }

    #[test]
    fn detects_hard_left_and_hard_right_stereo_pan_accurately() {
        let mut left_analyzer = AudioSpectrumAnalyzer::new(INTERNAL_SAMPLE_RATE);
        let left_pcm = synth_stereo_sine(800.0, 0.8, 0.0, FFT_SIZE * 3);
        let mut left_out = AudioTelemetry::default();
        left_analyzer.push_interleaved_stereo_batch(&left_pcm, |t| left_out = t);
        assert!(
            left_out.stereo_pan < -0.95,
            "expected hard-left pan ~ -1.0, got {}",
            left_out.stereo_pan
        );

        let mut right_analyzer = AudioSpectrumAnalyzer::new(INTERNAL_SAMPLE_RATE);
        let right_pcm = synth_stereo_sine(800.0, 0.0, 0.8, FFT_SIZE * 3);
        let mut right_out = AudioTelemetry::default();
        right_analyzer.push_interleaved_stereo_batch(&right_pcm, |t| right_out = t);
        assert!(
            right_out.stereo_pan > 0.95,
            "expected hard-right pan ~ +1.0, got {}",
            right_out.stereo_pan
        );
    }

    #[test]
    fn isolates_8khz_highs_and_populates_waveform_buffer() {
        let mut analyzer = AudioSpectrumAnalyzer::new(INTERNAL_SAMPLE_RATE);
        let pcm = synth_stereo_sine(8_000.0, 0.6, 0.6, FFT_SIZE * 3);
        let mut last = AudioTelemetry::default();
        analyzer.push_interleaved_stereo_batch(&pcm, |t| last = t);

        assert!(
            last.highs > 0.45,
            "expected strong 8 kHz highs, got {}",
            last.highs
        );
        assert!(last.sub_bass < 0.05);
        assert!(last.vocal_energy < 0.05);
        assert!(last.waveform_samples.iter().any(|&v| v.abs() > 0.2));
    }
}
