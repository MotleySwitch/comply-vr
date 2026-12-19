/// Phase-locked streaming stereo resampler.
///
/// Uses a single shared fractional phase accumulator for both left and right channels so
/// binaural phase offsets remain strictly aligned. When `src_rate == dst_rate`, operates as a
/// bit-exact pass-through.
#[derive(Debug, Clone)]
pub struct StereoResampler {
    src_rate: u32,
    dst_rate: u32,
    step: f64,
    phase: f64,
    prev_frame: [f32; 2],
    has_prev: bool,
}

impl StereoResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let src = src_rate.max(1);
        let dst = dst_rate.max(1);
        Self {
            src_rate: src,
            dst_rate: dst,
            step: src as f64 / dst as f64,
            phase: 0.0,
            prev_frame: [0.0, 0.0],
            has_prev: false,
        }
    }

    pub fn reconfigure(&mut self, src_rate: u32, dst_rate: u32) {
        let src = src_rate.max(1);
        let dst = dst_rate.max(1);
        if self.src_rate != src || self.dst_rate != dst {
            self.src_rate = src;
            self.dst_rate = dst;
            self.step = src as f64 / dst as f64;
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.prev_frame = [0.0, 0.0];
        self.has_prev = false;
    }

    pub fn is_passthrough(&self) -> bool {
        self.src_rate == self.dst_rate
    }

    /// Converts arbitrary interleaved `input` samples (`channels` >= 1) into interleaved stereo
    /// frames at `dst_rate`, appending results to `out`.
    pub fn process_interleaved(&mut self, input: &[f32], channels: usize, out: &mut Vec<f32>) {
        if channels == 0 || input.len() < channels {
            return;
        }
        let frame_count = input.len() / channels;

        if self.src_rate == self.dst_rate {
            out.reserve(frame_count * 2);
            for frame_idx in 0..frame_count {
                let [l, r] = extract_stereo_frame(input, frame_idx, channels);
                out.push(l);
                out.push(r);
            }
            if frame_count > 0 {
                self.prev_frame = extract_stereo_frame(input, frame_count - 1, channels);
                self.has_prev = true;
            }
            return;
        }

        let estimated_out = ((frame_count as f64) / self.step).ceil() as usize + 2;
        out.reserve(estimated_out * 2);

        if !self.has_prev {
            self.prev_frame = extract_stereo_frame(input, 0, channels);
            self.has_prev = true;
        }

        // Virtual stream index 0 is `prev_frame`; indices 1..=frame_count are `input[0..frame_count]`.
        let max_pos = frame_count as f64;
        while self.phase < max_pos {
            let idx0 = self.phase.floor() as usize;
            let frac = (self.phase - idx0 as f64) as f32;

            let f0 = if idx0 == 0 {
                self.prev_frame
            } else {
                extract_stereo_frame(input, idx0 - 1, channels)
            };
            let f1 = if idx0 < frame_count {
                extract_stereo_frame(input, idx0, channels)
            } else {
                extract_stereo_frame(input, frame_count - 1, channels)
            };

            out.push(f0[0] + (f1[0] - f0[0]) * frac);
            out.push(f0[1] + (f1[1] - f0[1]) * frac);
            self.phase += self.step;
        }

        self.phase -= max_pos;
        self.prev_frame = extract_stereo_frame(input, frame_count - 1, channels);
    }
}

#[inline]
fn extract_stereo_frame(input: &[f32], frame_idx: usize, channels: usize) -> [f32; 2] {
    let base = frame_idx * channels;
    match channels {
        1 => {
            let mono = input[base];
            [mono, mono]
        }
        2 => [input[base], input[base + 1]],
        _ => {
            // Preserve L/R stereo pair directly for multichannel tracks.
            [input[base], input[base + 1]]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_preserves_stereo_samples_bit_exactly() {
        let mut resampler = StereoResampler::new(48_000, 48_000);
        let input = vec![0.125, -0.75, 0.5, 0.25, -1.0, 1.0];
        let mut out = Vec::new();

        resampler.process_interleaved(&input, 2, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn resamples_44100_to_48000_with_accurate_output_length_and_stereo_separation() {
        let mut resampler = StereoResampler::new(44_100, 48_000);
        // 1 second of 44.1 kHz stereo where Left = +0.5, Right = -0.25.
        let mut input = Vec::with_capacity(44_100 * 2);
        for _ in 0..44_100 {
            input.push(0.5);
            input.push(-0.25);
        }

        let mut out = Vec::new();
        for chunk in input.chunks(1024 * 2) {
            resampler.process_interleaved(chunk, 2, &mut out);
        }

        let out_frames = out.len() / 2;
        assert!(
            (out_frames as i64 - 48_000).abs() <= 2,
            "expected ~48000 frames, got {out_frames}"
        );
        for frame in out.chunks_exact(2) {
            assert!((frame[0] - 0.5).abs() < 1e-4);
            assert!((frame[1] + 0.25).abs() < 1e-4);
        }
    }

    #[test]
    fn mono_input_duplicates_cleanly_to_stereo() {
        let mut resampler = StereoResampler::new(48_000, 48_000);
        let input = vec![0.25, -0.5, 0.75];
        let mut out = Vec::new();
        resampler.process_interleaved(&input, 1, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5, 0.75, 0.75]);
    }
}
