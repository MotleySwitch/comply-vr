pub mod analyzer;
pub mod mic_breath;
pub mod mixer;
pub mod telemetry;
pub mod triple_buffer;
pub mod worker;

use bevy::app::{App, Plugin, PreUpdate, Startup, Update};
use bevy::ecs::message::MessageReader;
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Res, ResMut};
use bevy::time::Time;
use comply_media::{AudioAuxBusHandle, DspAudioTap, INTERNAL_SAMPLE_RATE, MediaClock, PlaybackState};
use comply_safety::ComplySet;
use tracing::{info, warn};

pub use analyzer::{AudioSpectrumAnalyzer, FFT_SIZE, HOP_SIZE, LONG_TERM_ENVELOPE_SECS};
pub use mic_breath::{
    BreathEnvelopeProcessor, MAX_MEDITATIVE_BPM, MIC_BREATH_PRIVACY_NOTE, MIN_MEDITATIVE_BPM,
    MicBreathRuntime, MicBreathSyncConfig, MicBreathTelemetry,
};
pub use mixer::{
    BinauralBeatPreset, ChamberAmbienceConfig, ChamberAudioMixer, ChamberAudioRuntime,
    ChamberMixerControl, ChamberSfxEvent, ChamberSfxKind, DUAL_TAP_LEFT_DELAY_SECS,
    DUAL_TAP_RIGHT_DELAY_SECS, GAZE_FRICTION_MAX_GAIN, GAZE_PAINFUL_MAX_GAIN, NoiseBedMode,
    SPEECH_DUCK_GAIN_6DB,
    WHISPER_ECHO_DUAL_TAP_INTENSE_MAX_GAIN, WHISPER_ECHO_MAX_GAIN, WhisperEchoProcessor,
};
pub use telemetry::{AudioTelemetry, DspSmoothingConfig, WAVEFORM_POINTS};
pub use triple_buffer::{TripleBufferReader, TripleBufferWriter, triple_buffer};
pub use worker::DspWorkerHandle;

const IDLE_TIMEOUT_SECS: f32 = 0.12;

#[derive(Resource)]
struct DspRuntime {
    #[cfg(not(target_arch = "wasm32"))]
    _worker: DspWorkerHandle,
    #[cfg(target_arch = "wasm32")]
    worker: DspWorkerHandle,
    reader: TripleBufferReader<AudioTelemetry>,
    since_last_snapshot_secs: f32,
}

/// Real-time audio FFT, speech VAD, stereo correlation, and telemetry publishing plugin.
#[derive(Default)]
pub struct ComplyDspPlugin;

impl Plugin for ComplyDspPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioTelemetry>()
            .init_resource::<DspSmoothingConfig>()
            .init_resource::<ChamberAmbienceConfig>()
            .init_resource::<MicBreathSyncConfig>()
            .init_resource::<MicBreathTelemetry>()
            .init_resource::<MicBreathRuntime>()
            .add_message::<ChamberSfxEvent>()
            .add_systems(Startup, (start_dsp_worker, install_chamber_audio_mixer))
            .add_systems(
                PreUpdate,
                mic_breath::handle_emergency_eject_mic.after(ComplySet::SafetyWatchdog),
            )
            .add_systems(
                Update,
                (
                    sync_audio_telemetry,
                    sync_chamber_audio_mixer,
                    mic_breath::sync_mic_breath_stream,
                )
                    .chain()
                    .in_set(ComplySet::MediaSync),
            );

        info!(target: "comply::dsp", "Initialized ComplyDspPlugin");
    }
}

fn install_chamber_audio_mixer(
    mut commands: Commands,
    aux_bus: Option<Res<AudioAuxBusHandle>>,
) {
    let (mixer, control, sfx_prod) = ChamberAudioMixer::create_pair(INTERNAL_SAMPLE_RATE);
    if let Some(bus) = aux_bus {
        bus.0.install_aux_source(Box::new(mixer));
        info!(
            target: "comply::dsp",
            sample_rate = INTERNAL_SAMPLE_RATE,
            "Installed spatial chamber ambience, -6 dB speech-ducking & fundsp entrainment synth bus"
        );
    }
    commands.insert_resource(ChamberAudioRuntime::new(control, sfx_prod));
}

fn sync_chamber_audio_mixer(
    ambience: Res<ChamberAmbienceConfig>,
    telemetry: Res<AudioTelemetry>,
    runtime: Option<Res<ChamberAudioRuntime>>,
    mut sfx_events: MessageReader<ChamberSfxEvent>,
) {
    let Some(runtime) = runtime else {
        return;
    };
    runtime
        .control
        .sync_from_config(&ambience, telemetry.voice_active);
    for ev in sfx_events.read() {
        runtime.trigger_sfx(ev.kind);
    }
}

fn start_dsp_worker(mut commands: Commands, dsp_tap: Option<Res<DspAudioTap>>) {
    let Some(tap) = dsp_tap else {
        warn!(
            target: "comply::dsp",
            "DspAudioTap resource not found; DSP FFT worker not started"
        );
        return;
    };

    let Some(consumer) = tap.take_consumer() else {
        warn!(
            target: "comply::dsp",
            "DspAudioTap consumer already taken; skipping duplicate DSP worker"
        );
        return;
    };

    let sample_rate = tap.sample_rate();
    let (worker, reader) = DspWorkerHandle::spawn(consumer, sample_rate);
    commands.insert_resource(DspRuntime {
        #[cfg(not(target_arch = "wasm32"))]
        _worker: worker,
        #[cfg(target_arch = "wasm32")]
        worker,
        reader,
        since_last_snapshot_secs: IDLE_TIMEOUT_SECS,
    });

    info!(
        target: "comply::dsp",
        sample_rate,
        fft_size = FFT_SIZE,
        hop_size = HOP_SIZE,
        "Started background DSP/FFT worker thread"
    );
}

fn sync_audio_telemetry(
    time: Option<Res<Time>>,
    clock: Option<Res<MediaClock>>,
    smoothing: Res<DspSmoothingConfig>,
    runtime: Option<ResMut<DspRuntime>>,
    mut telemetry: ResMut<AudioTelemetry>,
) {
    let dt = time.map(|t| t.delta_secs()).unwrap_or(1.0 / 90.0);

    let Some(mut runtime) = runtime else {
        telemetry.decay_toward_silence(dt, &smoothing);
        return;
    };

    #[cfg(target_arch = "wasm32")]
    runtime.worker.poll_inline();

    let updated = runtime.reader.update();
    if updated {
        runtime.since_last_snapshot_secs = 0.0;
    } else {
        runtime.since_last_snapshot_secs += dt.max(0.0);
    }

    let playing = clock
        .as_deref()
        .map(|c| c.state() == PlaybackState::Playing)
        .unwrap_or(true);

    if playing && runtime.since_last_snapshot_secs <= IDLE_TIMEOUT_SECS {
        let latest = *runtime.reader.peek();
        telemetry.smooth_toward(&latest, dt, &smoothing);
    } else {
        telemetry.decay_toward_silence(dt, &smoothing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_media::{DspAudioTap, INTERNAL_SAMPLE_RATE};
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use ringbuf::traits::Producer;
    use std::f32::consts::PI;
    use std::thread;
    use std::time::Duration;
    use web_time::Instant;

    #[test]
    fn worker_publishes_audio_telemetry_into_bevy_with_sub_200us_main_thread_overhead() {
        let (mut tap_prod, dsp_tap) = DspAudioTap::create_pair();

        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(dsp_tap)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins((TimePlugin, ComplySafetyPlugin, ComplyDspPlugin));

        // Run Startup so the DSP worker thread takes the tap consumer.
        app.update();

        // Feed 0.25s of 1 kHz speech-band stereo sine wave into the lock-free tap.
        let frames = (INTERNAL_SAMPLE_RATE / 4) as usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
            let s = (2.0 * PI * 1_000.0 * t).sin() * 0.75;
            pcm.push(s);
            pcm.push(s);
        }
        let pushed = tap_prod.push_slice(&pcm);
        assert_eq!(pushed, pcm.len());

        // Wait briefly for background FFT worker to process hops and publish via triple buffer.
        let mut saw_voice = false;
        for _ in 0..60 {
            thread::sleep(Duration::from_millis(5));
            app.update();
            let t = *app.world().resource::<AudioTelemetry>();
            if t.sequence > 0 && t.voice_active && t.vocal_energy > 0.4 {
                saw_voice = true;
                break;
            }
        }
        assert!(
            saw_voice,
            "expected Bevy AudioTelemetry to report active 1 kHz vocal energy, got {:?}",
            app.world().resource::<AudioTelemetry>()
        );

        // Benchmark 500 main-thread Bevy updates to confirm < 0.2ms average overhead per frame.
        let start = Instant::now();
        for _ in 0..500 {
            app.update();
        }
        let avg_us = start.elapsed().as_micros() as f64 / 500.0;
        assert!(
            avg_us < 200.0,
            "expected main-thread DSP sync overhead < 200us, got {avg_us:.1}us"
        );
    }
}
