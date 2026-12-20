#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use ringbuf::HeapCons;
use ringbuf::traits::Consumer;

use crate::analyzer::{AudioSpectrumAnalyzer, HOP_SIZE};
use crate::telemetry::AudioTelemetry;
use crate::triple_buffer::{TripleBufferReader, TripleBufferWriter, triple_buffer};

#[cfg(any(target_arch = "wasm32", test))]
struct InlineDspProcessor {
    pcm_consumer: HeapCons<f32>,
    analyzer: AudioSpectrumAnalyzer,
    writer: TripleBufferWriter<AudioTelemetry>,
    chunk: Vec<f32>,
    has_carry: bool,
    carry_sample: f32,
}

#[cfg(any(target_arch = "wasm32", test))]
impl InlineDspProcessor {
    fn poll_hops(&mut self, max_hops: usize) {
        let mut hops_done = 0usize;
        while hops_done < max_hops {
            let start_offset = if self.has_carry {
                self.chunk[0] = self.carry_sample;
                1
            } else {
                0
            };
            let popped = self.pcm_consumer.pop_slice(&mut self.chunk[start_offset..]);
            if popped == 0 {
                break;
            }
            let total = start_offset + popped;
            let valid_len = total & !1;
            if valid_len > 0 {
                let writer = &mut self.writer;
                self.analyzer.push_interleaved_stereo_batch(
                    &self.chunk[..valid_len],
                    |telemetry| {
                        writer.publish(telemetry);
                        hops_done += 1;
                    },
                );
            }
            if total > valid_len {
                self.carry_sample = self.chunk[valid_len];
                self.has_carry = true;
            } else {
                self.has_carry = false;
            }
            if popped < self.chunk.len() - start_offset {
                break;
            }
        }
    }
}

/// Background DSP worker thread consuming lock-free PCM tap chunks and publishing
/// FFT telemetry snapshots into a wait-free triple buffer.
///
/// On `wasm32`, runs inline in budgeted chunks during `ComplySet::MediaSync` without OS threads.
pub struct DspWorkerHandle {
    #[cfg(not(target_arch = "wasm32"))]
    shutdown: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    join_handle: Option<JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    inline: Mutex<InlineDspProcessor>,
}

impl DspWorkerHandle {
    pub fn spawn(
        pcm_consumer: HeapCons<f32>,
        sample_rate: u32,
    ) -> (Self, TripleBufferReader<AudioTelemetry>) {
        let (writer, reader) = triple_buffer(AudioTelemetry::default());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let shutdown = Arc::new(AtomicBool::new(false));
            let worker_shutdown = Arc::clone(&shutdown);

            let join_handle = thread::Builder::new()
                .name("comply-dsp-fft".into())
                .spawn(move || {
                    dsp_worker_loop(pcm_consumer, sample_rate, writer, worker_shutdown);
                })
                .ok();

            (
                Self {
                    shutdown,
                    join_handle,
                },
                reader,
            )
        }
        #[cfg(target_arch = "wasm32")]
        {
            (
                Self {
                    inline: Mutex::new(InlineDspProcessor {
                        pcm_consumer,
                        analyzer: AudioSpectrumAnalyzer::new(sample_rate),
                        writer,
                        chunk: vec![0.0_f32; HOP_SIZE * 2 + 1],
                        has_carry: false,
                        carry_sample: 0.0,
                    }),
                },
                reader,
            )
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn poll_inline(&mut self) {
        if let Ok(mut guard) = self.inline.lock() {
            guard.poll_hops(4);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DspWorkerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn dsp_worker_loop(
    mut pcm_consumer: HeapCons<f32>,
    sample_rate: u32,
    mut writer: TripleBufferWriter<AudioTelemetry>,
    shutdown: Arc<AtomicBool>,
) {
    let mut analyzer = AudioSpectrumAnalyzer::new(sample_rate);
    let mut chunk = vec![0.0_f32; HOP_SIZE * 2 + 1];
    let mut has_carry = false;
    let mut carry_sample = 0.0_f32;

    while !shutdown.load(Ordering::Acquire) {
        let start_offset = if has_carry {
            chunk[0] = carry_sample;
            1
        } else {
            0
        };
        let popped = pcm_consumer.pop_slice(&mut chunk[start_offset..]);
        if popped == 0 {
            thread::sleep(Duration::from_millis(2));
            continue;
        }

        // Preserve any trailing odd sample across reads so L/R stereo alignment never shifts.
        let total = start_offset + popped;
        let valid_len = total & !1;
        if valid_len > 0 {
            analyzer.push_interleaved_stereo_batch(&chunk[..valid_len], |telemetry| {
                writer.publish(telemetry);
            });
        }
        if total > valid_len {
            carry_sample = chunk[valid_len];
            has_carry = true;
        } else {
            has_carry = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use ringbuf::HeapRb;
    use ringbuf::traits::{Producer, Split};

    use super::*;

    #[test]
    fn inline_dsp_processor_drains_odd_chunks_and_publishes_vocal_telemetry() {
        let sample_rate = 48_000_u32;
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, cons) = rb.split();
        let (writer, mut reader) = triple_buffer(AudioTelemetry::default());
        let mut inline = InlineDspProcessor {
            pcm_consumer: cons,
            analyzer: AudioSpectrumAnalyzer::new(sample_rate),
            writer,
            chunk: vec![0.0_f32; HOP_SIZE * 2 + 1],
            has_carry: false,
            carry_sample: 0.0,
        };

        // 4,096 stereo frames of a 500 Hz vocal-band sine wave pushed in odd sample batches (513).
        let frames = 4_096usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * 500.0 * (i as f32) / (sample_rate as f32)).sin()
                * 0.6;
            samples.push(s);
            samples.push(s);
        }

        let mut offset = 0usize;
        while offset < samples.len() {
            let end = (offset + 513).min(samples.len());
            let pushed = prod.push_slice(&samples[offset..end]);
            offset += pushed;
            inline.poll_hops(4);
        }
        for _ in 0..4 {
            inline.poll_hops(4);
        }

        assert!(
            reader.update(),
            "expected InlineDspProcessor to publish telemetry"
        );
        let telemetry = reader.peek().clone();
        assert!(
            telemetry.sequence >= 4,
            "expected >= 4 FFT hops, got {}",
            telemetry.sequence
        );
        assert!(
            telemetry.rms_total > 0.1,
            "expected non-trivial RMS energy, got {}",
            telemetry.rms_total
        );
        assert!(
            telemetry.vocal_energy > 0.1,
            "expected vocal energy at 500 Hz, got {}",
            telemetry.vocal_energy
        );
        assert!(telemetry.voice_active, "expected VAD active on 500 Hz tone");
        assert!(telemetry.sub_bass.is_finite());
        assert!(telemetry.bass.is_finite());
        assert!(telemetry.highs.is_finite());
    }
}
