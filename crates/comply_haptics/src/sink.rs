use std::sync::{Arc, Mutex};

use bevy::ecs::resource::Resource;
use comply_xr::{HandSide, XrHapticCommand, XrHapticOutputQueue};

/// Logical output channel for normalized haptic pulses.
///
/// Built-in VR controller channels map to OpenXR hands while `Custom(u8)` provides a clean
/// routing boundary for optional external haptic bridges (e.g., OSC, tactile vests, BLE devices).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum HapticChannel {
    LeftHand,
    RightHand,
    #[default]
    BothHands,
    /// Reserved for optional external haptic bridges outside standard OpenXR controllers.
    Custom(u8),
}

impl HapticChannel {
    pub const fn from_hand(hand: HandSide) -> Self {
        match hand {
            HandSide::Left => Self::LeftHand,
            HandSide::Right => Self::RightHand,
        }
    }
}

/// Origin category of a [`HapticEvent`] so sinks with per-source filters (e.g. `IntifaceDriveMode::SidecarOnly`)
/// can route pulses accurately without leaking non-sidecar triggers.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum HapticSource {
    #[default]
    Generic,
    SidecarCue,
    SubBassBeat,
    Restraint,
    ElasticRestraint,
    Lifecycle,
    FocusLock,
    Fractionation,
    NodReward,
    GazePunishment,
}

/// Normalized hardware-agnostic tactile pulse dispatched to all registered [`HapticSink`] outputs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticEvent {
    pub channel: HapticChannel,
    /// Normalized intensity (`0.0..=1.0`).
    pub intensity: f32,
    /// Target carrier frequency in Hz (`0.0` lets OpenXR choose the controller's default resonance).
    pub frequency_hz: f32,
    /// Pulse duration in milliseconds (`10..=2000`).
    pub duration_ms: u32,
    /// Origin category for downstream sink filtering (defaults to `HapticSource::Generic`).
    pub source: HapticSource,
}

impl HapticEvent {
    pub const fn new(
        channel: HapticChannel,
        intensity: f32,
        frequency_hz: f32,
        duration_ms: u32,
    ) -> Self {
        Self {
            channel,
            intensity,
            frequency_hz,
            duration_ms,
            source: HapticSource::Generic,
        }
    }

    pub const fn with_source(mut self, source: HapticSource) -> Self {
        self.source = source;
        self
    }

    /// Clamps non-finite and out-of-range fields to safe hardware limits.
    pub fn sanitized(self) -> Self {
        let intensity = if self.intensity.is_finite() {
            self.intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let frequency_hz = if self.frequency_hz.is_finite() {
            self.frequency_hz.clamp(0.0, 500.0)
        } else {
            0.0
        };
        Self {
            channel: self.channel,
            intensity,
            frequency_hz,
            duration_ms: self.duration_ms.clamp(10, 2_000),
            source: self.source,
        }
    }

    /// Scales intensity by `gain` (`0.0..=1.0`) and returns a sanitized copy.
    pub fn scaled(self, gain: f32) -> Self {
        let g = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut s = self.sanitized();
        s.intensity = (s.intensity * g).clamp(0.0, 1.0);
        s
    }
}

/// Modular output trait for VR controller haptics and optional external haptic bridges.
pub trait HapticSink: Send + Sync + 'static {
    /// Human-readable sink identifier for structured logging.
    fn name(&self) -> &'static str;

    /// Returns `true` for external sinks (e.g. Intiface Central) that manage their own independent
    /// enable toggle and intensity ceiling rather than sharing VR controller `enable_controller_haptics` / `haptic_gain`.
    fn is_independent_external(&self) -> bool {
        false
    }

    /// Returns `true` if this sink is currently active and able to accept events.
    fn is_accepting(&self) -> bool {
        true
    }

    /// Sends a normalized, gain-scaled haptic pulse to the sink.
    fn send(&mut self, event: HapticEvent);

    /// Immediately halts vibration on a single VR hand channel (used when an elastic restraint
    /// returns to rest so motor inertia stops cleanly without interrupting the opposite hand).
    fn stop_hand(&mut self, _hand: HandSide) {}

    /// Immediately halts all active and queued vibrations (`0ms` residual vibration).
    fn stop_all(&mut self);
}

/// OpenXR controller [`HapticSink`] forwarding normalized events to left/right hands via `comply_xr`.
#[derive(Debug, Clone)]
pub struct OpenXrHapticSink {
    queue: XrHapticOutputQueue,
}

impl OpenXrHapticSink {
    pub fn new(queue: XrHapticOutputQueue) -> Self {
        Self { queue }
    }

    pub fn queue(&self) -> &XrHapticOutputQueue {
        &self.queue
    }
}

impl HapticSink for OpenXrHapticSink {
    fn name(&self) -> &'static str {
        "openxr_controllers"
    }

    fn send(&mut self, event: HapticEvent) {
        let e = event.sanitized();
        if e.intensity <= 0.001 {
            return;
        }
        let duration_ns = (e.duration_ms as i64) * 1_000_000;
        let push_hand = |hand: HandSide| {
            self.queue.push(XrHapticCommand::Pulse {
                hand,
                amplitude: e.intensity,
                frequency_hz: e.frequency_hz,
                duration_ns,
            });
        };

        match e.channel {
            HapticChannel::LeftHand => push_hand(HandSide::Left),
            HapticChannel::RightHand => push_hand(HandSide::Right),
            HapticChannel::BothHands => {
                push_hand(HandSide::Left);
                push_hand(HandSide::Right);
            }
            // Reserved for external haptic bridges (non-OpenXR devices).
            HapticChannel::Custom(_) => {}
        }
    }

    fn stop_hand(&mut self, hand: HandSide) {
        self.queue.push(XrHapticCommand::Stop { hand });
    }

    fn stop_all(&mut self) {
        self.queue.stop_all_immediately();
    }
}

/// Central multi-sink haptic router enforcing global enable flag, `SessionDefaults.haptic_gain`
/// scaling, and instant emergency/pause cutoff across all registered [`HapticSink`]s.
#[derive(Resource)]
pub struct HapticRouter {
    sinks: Vec<Box<dyn HapticSink>>,
    pub enabled: bool,
    pub gain: f32,
    pub emergency_locked: bool,
    pub total_events_dispatched: u64,
    pub total_stop_all_calls: u64,
}

impl Default for HapticRouter {
    fn default() -> Self {
        Self {
            sinks: Vec::new(),
            enabled: true,
            gain: 0.70,
            emergency_locked: false,
            total_events_dispatched: 0,
            total_stop_all_calls: 0,
        }
    }
}

impl HapticRouter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a new [`HapticSink`] (OpenXR controller sink, external bridge, or mock sink).
    pub fn register_sink(&mut self, sink: impl HapticSink) {
        self.sinks.push(Box::new(sink));
    }

    /// Replaces all registered sinks (useful in tests or custom host integrations).
    pub fn clear_sinks(&mut self) {
        self.sinks.clear();
    }

    pub fn sink_count(&self) -> usize {
        self.sinks.len()
    }

    /// Dispatches `event` to registered sinks unless emergency-locked.
    ///
    /// VR controller sinks obey `self.enabled` & `self.gain`; independent external sinks (e.g.
    /// Intiface Central) obey their own enable flag & intensity ceiling so disabling VR controller
    /// haptics never silently breaks external hardware.
    pub fn dispatch(&mut self, event: HapticEvent) -> bool {
        if self.emergency_locked {
            return false;
        }
        let clean = event.sanitized();
        if clean.intensity <= 0.001 {
            return false;
        }
        let scaled = clean.scaled(self.gain);
        let mut dispatched_any = false;
        for sink in &mut self.sinks {
            if sink.is_independent_external() {
                if sink.is_accepting() {
                    sink.send(clean);
                    dispatched_any = true;
                }
            } else if self.enabled && scaled.intensity > 0.001 {
                sink.send(scaled);
                dispatched_any = true;
            }
        }
        if dispatched_any {
            self.total_events_dispatched = self.total_events_dispatched.saturating_add(1);
        }
        dispatched_any
    }

    /// Immediately stops vibration on a single VR controller hand (never affects external sinks).
    pub fn stop_hand(&mut self, hand: HandSide) {
        for sink in &mut self.sinks {
            if !sink.is_independent_external() {
                sink.stop_hand(hand);
            }
        }
    }

    /// Immediately invokes `stop_all()` on every registered sink (`0ms` residual vibration).
    pub fn stop_all(&mut self) {
        for sink in &mut self.sinks {
            sink.stop_all();
        }
        self.total_stop_all_calls = self.total_stop_all_calls.saturating_add(1);
    }
}

/// Shared observable state for [`RecordingHapticSink`] (used in unit tests & telemetry diagnostics).
#[derive(Debug, Default, Clone)]
pub struct RecordingSinkLog {
    pub events: Vec<HapticEvent>,
    pub stop_hand_calls: Vec<HandSide>,
    pub stop_all_count: u32,
    pub currently_vibrating: bool,
}

/// Thread-safe mock [`HapticSink`] recording every dispatched [`HapticEvent`] and `stop_all()` call.
#[derive(Debug, Clone, Default)]
pub struct RecordingHapticSink {
    pub log: Arc<Mutex<RecordingSinkLog>>,
}

impl RecordingHapticSink {
    pub fn new() -> (Self, Arc<Mutex<RecordingSinkLog>>) {
        let log = Arc::new(Mutex::new(RecordingSinkLog::default()));
        (
            Self {
                log: Arc::clone(&log),
            },
            log,
        )
    }
}

impl HapticSink for RecordingHapticSink {
    fn name(&self) -> &'static str {
        "recording_mock_sink"
    }

    fn send(&mut self, event: HapticEvent) {
        if let Ok(mut guard) = self.log.lock() {
            guard.events.push(event);
            guard.currently_vibrating = true;
        }
    }

    fn stop_hand(&mut self, hand: HandSide) {
        if let Ok(mut guard) = self.log.lock() {
            guard.stop_hand_calls.push(hand);
            guard.currently_vibrating = false;
        }
    }

    fn stop_all(&mut self) {
        if let Ok(mut guard) = self.log.lock() {
            guard.stop_all_count = guard.stop_all_count.saturating_add(1);
            guard.currently_vibrating = false;
        }
    }
}
