use std::sync::Mutex;

use bevy::ecs::resource::Resource;
use ringbuf::HeapCons;
use ringbuf::traits::Split;

use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE};

/// Capacity of the lock-free DSP tap ring buffer (1 full second of 48 kHz stereo f32 PCM).
pub const DSP_TAP_CAPACITY_SAMPLES: usize = (INTERNAL_SAMPLE_RATE as usize) * INTERNAL_CHANNELS;

/// Holds the consumer end of the lock-free PCM tap ring buffer so `comply_dsp` (`FEAT-07`)
/// can take ownership of it on startup and analyze real-time audio without touching the audio callback.
#[derive(Resource)]
pub struct DspAudioTap {
    sample_rate: u32,
    channels: usize,
    consumer: Mutex<Option<HeapCons<f32>>>,
}

impl DspAudioTap {
    pub fn create_pair() -> (ringbuf::HeapProd<f32>, Self) {
        let rb = ringbuf::HeapRb::<f32>::new(DSP_TAP_CAPACITY_SAMPLES);
        let (prod, cons) = rb.split();
        let tap = Self {
            sample_rate: INTERNAL_SAMPLE_RATE,
            channels: INTERNAL_CHANNELS,
            consumer: Mutex::new(Some(cons)),
        };
        (prod, tap)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Takes ownership of the lock-free consumer handle (intended for the `comply_dsp` worker thread).
    pub fn take_consumer(&self) -> Option<HeapCons<f32>> {
        self.consumer.lock().ok().and_then(|mut guard| guard.take())
    }
}
