#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
use std::f32::consts::TAU;
#[cfg(target_arch = "wasm32")]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use web_time::Instant;

use bevy::ecs::resource::Resource;
#[cfg(not(target_arch = "wasm32"))]
use comply_safety::IntifaceConnectionState;
use comply_safety::{IntifaceConfig, IntifaceDriveMode, IntifaceStatusSnapshot};
#[cfg(not(target_arch = "wasm32"))]
use tracing::{debug, info, warn};

#[cfg(not(target_arch = "wasm32"))]
use crate::buttplug::{
    ButtplugDevice, ButtplugServerMessage, encode_linear_cmd, encode_ping,
    encode_request_device_list, encode_request_server_info, encode_scalar_cmd,
    encode_start_scanning, encode_stop_all_devices, parse_server_messages,
};
use crate::sink::{HapticEvent, HapticSink, HapticSource};
#[cfg(not(target_arch = "wasm32"))]
use crate::ws_client::WsClient;

/// Minimum interval between outbound `ScalarCmd` updates (`50ms` = `<= 20 Hz` BLE-safe rate).
pub const INTIFACE_SCALAR_MIN_INTERVAL_MS: u64 = 50;

/// Minimum interval between outbound `LinearCmd` updates (`300ms` = smooth strokes without flooding).
pub const INTIFACE_LINEAR_MIN_INTERVAL_MS: u64 = 300;

/// Deadband threshold preventing redundant identical Bluetooth packets.
pub const INTIFACE_SCALAR_DEADBAND: f32 = 0.015;

/// Safe intensity used for the Intake Lobby pre-session "Test Pulse" confirmation button.
pub const INTIFACE_TEST_PULSE_INTENSITY: f32 = 0.25;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
enum WorkerCmd {
    UpdateConfig(IntifaceConfig),
    StartScan,
    SetContinuousScalar(f32),
    SetContinuousScalarAbrupt(f32),
    PulseScalar { intensity: f32, duration_ms: u32 },
    SetLinear { position: f32, duration_ms: u32 },
    TestPulse,
    EmergencyStopAll,
    SetMuted(bool),
    Shutdown,
}

#[cfg(not(target_arch = "wasm32"))]
struct SharedBridge {
    tx: Mutex<mpsc::Sender<WorkerCmd>>,
    status: Mutex<IntifaceStatusSnapshot>,
    status_version: AtomicU64,
    enabled: AtomicBool,
    sidecar_only: AtomicBool,
    emergency_epoch: AtomicU64,
    muted: AtomicBool,
    shutdown: AtomicBool,
}

/// Thread-safe handle to the background Intiface Central worker (stored as a Bevy `Resource`
/// and shared with [`IntifaceHapticSink`]).
#[derive(Resource, Clone)]
pub struct IntifaceBridgeHandle {
    #[cfg(not(target_arch = "wasm32"))]
    shared: Arc<SharedBridge>,
    #[cfg(not(target_arch = "wasm32"))]
    _worker_guard: Arc<WorkerJoinGuard>,
    #[cfg(target_arch = "wasm32")]
    web_runtime: Arc<crate::web_intiface::WebIntifaceRuntime>,
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerJoinGuard {
    shared: Arc<SharedBridge>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerJoinGuard {
    fn drop(&mut self) {
        self.shared.emergency_epoch.fetch_add(1, Ordering::SeqCst);
        self.shared.shutdown.store(true, Ordering::SeqCst);
        if let Ok(tx) = self.shared.tx.lock() {
            let _ = tx.send(WorkerCmd::EmergencyStopAll);
            let _ = tx.send(WorkerCmd::Shutdown);
        }
        if let Ok(mut guard) = self.handle.lock()
            && let Some(join) = guard.take()
        {
            let _ = join.join();
        }
    }
}

impl IntifaceBridgeHandle {
    /// Spawns the dormant background worker thread (opens ZERO sockets until `enabled == true`).
    pub fn spawn() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = mpsc::channel();
            let shared = Arc::new(SharedBridge {
                tx: Mutex::new(tx),
                status: Mutex::new(IntifaceStatusSnapshot::default()),
                status_version: AtomicU64::new(0),
                enabled: AtomicBool::new(false),
                sidecar_only: AtomicBool::new(false),
                emergency_epoch: AtomicU64::new(0),
                muted: AtomicBool::new(false),
                shutdown: AtomicBool::new(false),
            });

            let thread_shared = Arc::clone(&shared);
            let join = thread::Builder::new()
                .name("comply-intiface-worker".to_string())
                .spawn(move || run_intiface_worker(thread_shared, rx))
                .expect("spawn Intiface worker thread");

            let guard = Arc::new(WorkerJoinGuard {
                shared: Arc::clone(&shared),
                handle: Mutex::new(Some(join)),
            });

            Self {
                shared,
                _worker_guard: guard,
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                web_runtime: Arc::new(crate::web_intiface::WebIntifaceRuntime::new()),
            }
        }
    }

    pub fn update_config(&self, cfg: IntifaceConfig) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.enabled.store(cfg.enabled, Ordering::Release);
            self.shared.sidecar_only.store(
                cfg.drive_mode == IntifaceDriveMode::SidecarOnly,
                Ordering::Release,
            );
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::UpdateConfig(cfg));
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.update_config(cfg);
        }
    }

    pub fn is_enabled(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.enabled.load(Ordering::Acquire)
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.is_enabled()
        }
    }

    pub fn is_sidecar_only(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.sidecar_only.load(Ordering::Acquire)
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.is_sidecar_only()
        }
    }

    pub fn status_version(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.status_version.load(Ordering::Acquire)
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.status_version()
        }
    }

    pub fn start_scan(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(tx) = self.shared.tx.lock() {
            let _ = tx.send(WorkerCmd::StartScan);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.start_scan();
        }
    }

    pub fn send_test_pulse(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(tx) = self.shared.tx.lock() {
            let _ = tx.send(WorkerCmd::TestPulse);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.send_test_pulse();
        }
    }

    pub fn set_continuous_scalar(&self, intensity: f32) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.shared.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::SetContinuousScalar(intensity));
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.set_continuous_scalar(intensity);
        }
    }

    /// Sets continuous scalar intensity with abrupt onset (bypasses upward slew ramp, strictly `<= max_intensity_cap`).
    pub fn set_continuous_scalar_abrupt(&self, intensity: f32) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.shared.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::SetContinuousScalarAbrupt(intensity));
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.set_continuous_scalar_abrupt(intensity);
        }
    }

    pub fn pulse_scalar(&self, intensity: f32, duration_ms: u32) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.shared.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::PulseScalar {
                    intensity,
                    duration_ms,
                });
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.pulse_scalar(intensity, duration_ms);
        }
    }

    pub fn set_linear(&self, position: f32, duration_ms: u32) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.shared.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::SetLinear {
                    position,
                    duration_ms,
                });
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.set_linear(position, duration_ms);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.muted.store(muted, Ordering::SeqCst);
            if muted {
                self.emergency_stop_all();
            }
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::SetMuted(muted));
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.set_muted(muted);
        }
    }

    pub fn is_muted(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.muted.load(Ordering::Relaxed)
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.is_muted()
        }
    }

    /// Immediately preempts queued commands and transmits `StopAllDevices` on the wire (`0ms` throttle bypass).
    pub fn emergency_stop_all(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared.emergency_epoch.fetch_add(1, Ordering::SeqCst);
            if let Ok(tx) = self.shared.tx.lock() {
                let _ = tx.send(WorkerCmd::EmergencyStopAll);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.emergency_stop_all();
        }
    }

    /// Advances the main-thread `wasm32` WebSocket poll/flush cycle (no-op on native worker thread).
    pub fn poll_web(&self) {
        #[cfg(target_arch = "wasm32")]
        self.web_runtime.poll();
    }

    pub fn status_snapshot(&self) -> IntifaceStatusSnapshot {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.shared
                .status
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_runtime.status_snapshot()
        }
    }
}

/// [`HapticSink`] forwarding normalized discrete pulses and emergency cutoffs to Intiface Central.
#[derive(Clone)]
pub struct IntifaceHapticSink {
    bridge: IntifaceBridgeHandle,
}

impl IntifaceHapticSink {
    pub fn new(bridge: IntifaceBridgeHandle) -> Self {
        Self { bridge }
    }
}

impl HapticSink for IntifaceHapticSink {
    fn name(&self) -> &'static str {
        "intiface_central"
    }

    fn is_independent_external(&self) -> bool {
        true
    }

    fn is_accepting(&self) -> bool {
        self.bridge.is_enabled() && !self.bridge.is_muted()
    }

    fn send(&mut self, event: HapticEvent) {
        if !self.bridge.is_enabled() || self.bridge.is_muted() {
            return;
        }
        if matches!(
            event.source,
            HapticSource::ElasticRestraint | HapticSource::GazePunishment
        ) {
            // Elastic hand-pull & coarse VR look-away bursts belong strictly to VR controllers;
            // Intiface look-away behavior is routed through PleasureDenial / AversivePulse in
            // `drive_intiface_conditioning_envelope`.
            return;
        }
        if self.bridge.is_sidecar_only() && event.source != HapticSource::SidecarCue {
            return;
        }
        let e = event.sanitized();
        if e.intensity <= 0.001 {
            return;
        }
        self.bridge.pulse_scalar(e.intensity, e.duration_ms);
    }

    fn stop_all(&mut self) {
        self.bridge.emergency_stop_all();
    }
}

/// Computes smooth continuous scalar intensity (`0.0..=1.0`) and optional breathing-synced linear
/// target position (`0.15..=0.85`) for Intiface devices during `ConditioningActive`.
pub fn compute_intiface_conditioning_targets(
    drive_mode: IntifaceDriveMode,
    sub_bass_smooth: f32,
    rms_smooth: f32,
    breath_phase: f32,
    surrender_depth: f32,
    gain: f32,
) -> (f32, Option<f32>) {
    let g = gain.clamp(0.0, 1.0);
    let sub = sub_bass_smooth.clamp(0.0, 1.0);
    let rms = rms_smooth.clamp(0.0, 1.0);
    let surrender = surrender_depth.clamp(0.0, 1.0);
    // Smooth `[0..1]` sinusoidal breathing tide synced to `ConditioningState.breath_phase`.
    let breath_wave = 0.5 - 0.5 * (breath_phase * TAU).cos();

    let audio_env = (sub * 0.78 + rms * 0.34).clamp(0.0, 1.0);
    let breath_env = (0.12 + 0.68 * breath_wave * (0.45 + 0.55 * surrender)).clamp(0.0, 1.0);

    let (raw_scalar, linear_pos) = match drive_mode {
        IntifaceDriveMode::AudioAndBreath => {
            let blended = (audio_env * 0.58 + breath_env * 0.42).clamp(0.0, 1.0);
            let pos = 0.18 + 0.64 * breath_wave;
            (blended, Some(pos))
        }
        IntifaceDriveMode::SubBassEnvelope => {
            let pos = 0.20 + 0.60 * audio_env;
            (audio_env, Some(pos))
        }
        IntifaceDriveMode::BreathingWave => {
            let pos = 0.15 + 0.70 * breath_wave;
            (breath_env, Some(pos))
        }
        IntifaceDriveMode::SidecarOnly => (0.0, None),
    };

    ((raw_scalar * g).clamp(0.0, 1.0), linear_pos)
}

// -----------------------------------------------------------------------------
// Background Worker Loop (Zero Main-Thread Blocking)
// -----------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
struct WorkerRuntime {
    config: IntifaceConfig,
    ws: Option<WsClient>,
    next_msg_id: u32,
    handshake_complete: bool,
    server_name: Option<String>,
    max_ping_time_ms: u32,
    devices: BTreeMap<u32, ButtplugDevice>,
    scanning: bool,
    muted: bool,
    last_error: Option<String>,

    // Reconnect & heartbeat timers
    next_reconnect_at: Instant,
    reconnect_backoff_secs: u64,
    last_ping_sent: Instant,

    // Output state, BLE throttling & slew-rate smoothing
    continuous_scalar: f32,
    bypass_upward_slew: bool,
    active_pulses: Vec<(f32, Instant)>,
    smoothed_scalar: f32,
    last_sent_scalar: f32,
    last_scalar_sent_at: Instant,
    last_tick_at: Instant,

    pending_linear: Option<(f32, u32)>,
    last_linear_sent_at: Instant,
    last_seen_emergency_epoch: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl WorkerRuntime {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            config: IntifaceConfig::default(),
            ws: None,
            next_msg_id: 1,
            handshake_complete: false,
            server_name: None,
            max_ping_time_ms: 0,
            devices: BTreeMap::new(),
            scanning: false,
            muted: false,
            last_error: None,
            next_reconnect_at: now,
            reconnect_backoff_secs: 1,
            last_ping_sent: now,
            continuous_scalar: 0.0,
            bypass_upward_slew: false,
            active_pulses: Vec::with_capacity(8),
            smoothed_scalar: 0.0,
            last_sent_scalar: 0.0,
            last_scalar_sent_at: now - Duration::from_secs(1),
            last_tick_at: now,
            pending_linear: None,
            last_linear_sent_at: now - Duration::from_secs(1),
            last_seen_emergency_epoch: 0,
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_msg_id;
        self.next_msg_id = self.next_msg_id.wrapping_add(1).max(1);
        id
    }

    fn publish_status(&self, shared: &SharedBridge) {
        let state = if !self.config.enabled {
            IntifaceConnectionState::Disabled
        } else if self.ws.is_some() && self.handshake_complete {
            IntifaceConnectionState::Connected
        } else if self.ws.is_some() {
            IntifaceConnectionState::Connecting
        } else if self.last_error.is_some() {
            IntifaceConnectionState::Error
        } else {
            IntifaceConnectionState::Disconnected
        };

        let device_summary = if self.devices.is_empty() {
            String::new()
        } else {
            self.devices
                .values()
                .map(|d| format!("{} ({})", d.device_name, d.capability_tag()))
                .collect::<Vec<_>>()
                .join(", ")
        };

        if let Ok(mut guard) = shared.status.lock() {
            *guard = IntifaceStatusSnapshot {
                state,
                server_name: self.server_name.clone(),
                connected_device_count: self.devices.len(),
                device_summary,
                scanning: self.scanning,
                muted_for_session: self.muted,
                last_error: self.last_error.clone(),
            };
        }
        shared.status_version.fetch_add(1, Ordering::Release);
    }

    fn push_pulse(&mut self, intensity: f32, duration_ms: u32) {
        let now = Instant::now();
        self.active_pulses.retain(|&(_, exp)| exp > now);
        if self.active_pulses.len() >= 16 {
            self.active_pulses.remove(0);
        }
        let expires = now + Duration::from_millis(duration_ms.clamp(20, 2_000) as u64);
        self.active_pulses
            .push((intensity.clamp(0.0, 1.0), expires));
    }

    fn current_pulse_scalar(&mut self, now: Instant) -> f32 {
        self.active_pulses.retain(|&(_, exp)| exp > now);
        self.active_pulses
            .iter()
            .map(|&(val, _)| val)
            .fold(0.0_f32, f32::max)
    }

    fn schedule_reconnect_backoff(&mut self) {
        let delay = self.reconnect_backoff_secs.clamp(1, 16);
        self.next_reconnect_at = Instant::now() + Duration::from_secs(delay);
        self.reconnect_backoff_secs = (delay * 2).min(16);
    }

    fn send_stop_all_now(&mut self) {
        self.continuous_scalar = 0.0;
        self.bypass_upward_slew = false;
        self.active_pulses.clear();
        self.smoothed_scalar = 0.0;
        self.last_sent_scalar = 0.0;
        self.pending_linear = None;

        if self.ws.is_some() {
            let id = self.alloc_id();
            let msg = encode_stop_all_devices(id);
            if let Some(ws) = self.ws.as_mut()
                && let Err(err) = ws.send_text(&msg)
            {
                debug!(target: "comply::haptics", error = %err, "Failed sending StopAllDevices");
                self.disconnect(Some(err.to_string()));
            }
        }
    }

    fn disconnect(&mut self, error: Option<String>) {
        if let Some(mut ws) = self.ws.take() {
            let id = self.alloc_id();
            let _ = ws.send_text(&encode_stop_all_devices(id));
            let _ = ws.send_close();
        }
        self.handshake_complete = false;
        self.server_name = None;
        self.devices.clear();
        self.scanning = false;
        self.continuous_scalar = 0.0;
        self.active_pulses.clear();
        self.smoothed_scalar = 0.0;
        self.last_sent_scalar = 0.0;
        self.pending_linear = None;
        self.last_error = error;
    }

    fn try_connect(&mut self, shared: &SharedBridge) {
        let (host, port, path) = match self.config.parse_endpoint() {
            Ok(parsed) => parsed,
            Err(err) => {
                warn!(target: "comply::haptics", error = %err, "Rejected Intiface endpoint");
                self.last_error = Some(err);
                self.schedule_reconnect_backoff();
                self.publish_status(shared);
                return;
            }
        };

        self.last_error = None;
        if let Ok(mut s) = shared.status.lock() {
            s.state = IntifaceConnectionState::Connecting;
        }
        shared.status_version.fetch_add(1, Ordering::Release);

        match WsClient::connect(&host, port, &path, Duration::from_millis(600)) {
            Ok(mut ws) => {
                let id = self.alloc_id();
                if let Err(err) = ws.send_text(&encode_request_server_info(id, "COMPLY // VR")) {
                    self.last_error = Some(format!("Handshake send failed: {err}"));
                    self.schedule_reconnect_backoff();
                    self.publish_status(shared);
                    return;
                }
                info!(
                    target: "comply::haptics",
                    endpoint = %self.config.endpoint,
                    "Connected TCP/WebSocket to Intiface Central; awaiting ServerInfo"
                );
                self.ws = Some(ws);
                self.handshake_complete = false;
                self.last_ping_sent = Instant::now();
                self.last_tick_at = Instant::now();
                self.publish_status(shared);
            }
            Err(err) => {
                debug!(
                    target: "comply::haptics",
                    endpoint = %self.config.endpoint,
                    error = %err,
                    "Intiface Central not reachable yet; will retry"
                );
                self.last_error = Some(format!(
                    "Waiting for Intiface Central at {} ({})",
                    self.config.endpoint, err
                ));
                self.schedule_reconnect_backoff();
                self.publish_status(shared);
            }
        }
    }

    fn handle_server_packet(&mut self, raw: &str, shared: &SharedBridge) {
        let messages = parse_server_messages(raw);
        let mut status_dirty = false;

        for msg in messages {
            match msg {
                ButtplugServerMessage::ServerInfo {
                    server_name,
                    message_version,
                    max_ping_time_ms,
                } => {
                    if message_version < crate::buttplug::BUTTPLUG_PROTOCOL_VERSION {
                        let err = format!(
                            "Intiface Central protocol v{message_version} unsupported (requires Buttplug v{})",
                            crate::buttplug::BUTTPLUG_PROTOCOL_VERSION
                        );
                        warn!(target: "comply::haptics", %err);
                        self.disconnect(Some(err));
                        self.schedule_reconnect_backoff();
                        self.publish_status(shared);
                        return;
                    }
                    info!(
                        target: "comply::haptics",
                        server = %server_name,
                        protocol = message_version,
                        max_ping_ms = max_ping_time_ms,
                        "Intiface Central Buttplug handshake complete"
                    );
                    self.handshake_complete = true;
                    self.reconnect_backoff_secs = 1;
                    self.server_name = Some(server_name);
                    self.max_ping_time_ms = max_ping_time_ms;
                    self.last_error = None;
                    status_dirty = true;

                    // Query existing paired devices immediately upon handshake.
                    let req_id = self.alloc_id();
                    if let Some(ws) = self.ws.as_mut()
                        && let Err(err) = ws.send_text(&encode_request_device_list(req_id))
                    {
                        self.disconnect(Some(format!("DeviceList request failed: {err}")));
                        self.schedule_reconnect_backoff();
                        self.publish_status(shared);
                        return;
                    }
                }
                ButtplugServerMessage::DeviceList(devs) => {
                    self.devices.clear();
                    for dev in devs {
                        self.devices.insert(dev.device_index, dev);
                    }
                    status_dirty = true;
                }
                ButtplugServerMessage::DeviceAdded(dev) => {
                    info!(
                        target: "comply::haptics",
                        index = dev.device_index,
                        capability = dev.capability_tag(),
                        "Intiface device connected"
                    );
                    self.devices.insert(dev.device_index, dev);
                    status_dirty = true;
                }
                ButtplugServerMessage::DeviceRemoved { device_index } => {
                    self.devices.remove(&device_index);
                    status_dirty = true;
                }
                ButtplugServerMessage::ScanningFinished => {
                    self.scanning = false;
                    status_dirty = true;
                }
                ButtplugServerMessage::Error {
                    error_message,
                    error_code,
                    ..
                } => {
                    warn!(
                        target: "comply::haptics",
                        code = error_code,
                        msg = %error_message,
                        "Intiface Central returned protocol error"
                    );
                    self.last_error = Some(error_message);
                    status_dirty = true;
                }
                ButtplugServerMessage::Ok { .. } => {}
            }
        }

        if status_dirty {
            self.publish_status(shared);
        }
    }

    fn flush_actuators(&mut self, now: Instant) {
        if !self.handshake_complete || self.ws.is_none() || self.devices.is_empty() || self.muted {
            return;
        }

        let dt = now
            .saturating_duration_since(self.last_tick_at)
            .as_secs_f32()
            .clamp(0.001, 0.25);
        self.last_tick_at = now;

        // Expire finished discrete pulses cleanly and compute max active pulse envelope.
        let pulse_scalar = self.current_pulse_scalar(now);

        let cap = self.config.max_intensity_cap.clamp(0.05, 1.0);
        let desired = self.continuous_scalar.max(pulse_scalar).clamp(0.0, cap);

        // Slew-rate limit upward ramps unless Painful aversive burst requested abrupt onset (still <= cap & <= 20 Hz).
        if desired > self.smoothed_scalar && !self.bypass_upward_slew {
            let max_step = self.config.max_slew_rate_per_sec.clamp(0.25, 5.0) * dt;
            self.smoothed_scalar = (self.smoothed_scalar + max_step).min(desired);
        } else {
            self.smoothed_scalar = desired;
        }

        // BLE-safe <= 20 Hz scalar output with deadband suppression (always send 0.0 stop immediately).
        let scalar_due = now.saturating_duration_since(self.last_scalar_sent_at)
            >= Duration::from_millis(INTIFACE_SCALAR_MIN_INTERVAL_MS);
        let stopping_to_zero = self.smoothed_scalar <= 0.001 && self.last_sent_scalar > 0.001;
        let delta_enough =
            (self.smoothed_scalar - self.last_sent_scalar).abs() >= INTIFACE_SCALAR_DEADBAND;

        if stopping_to_zero || (scalar_due && delta_enough) {
            let out_val = if self.smoothed_scalar <= 0.001 {
                0.0
            } else {
                self.smoothed_scalar.clamp(0.0, cap)
            };
            let mut next_id = self.next_msg_id;
            let mut write_err: Option<std::io::Error> = None;
            let mut actuator_scratch: Vec<(u32, f32, &str)> = Vec::new();
            if let Some(ws) = self.ws.as_mut() {
                for dev in self.devices.values() {
                    if dev.scalar_actuators.is_empty() {
                        continue;
                    }
                    let id = next_id;
                    next_id = next_id.wrapping_add(1).max(1);
                    actuator_scratch.clear();
                    for a in &dev.scalar_actuators {
                        actuator_scratch.push((a.index, out_val, a.actuator_type.as_str()));
                    }
                    let packet = encode_scalar_cmd(id, dev.device_index, &actuator_scratch);
                    if let Err(err) = ws.send_text(&packet) {
                        write_err = Some(err);
                        break;
                    }
                }
            }
            self.next_msg_id = next_id;
            if let Some(err) = write_err {
                self.disconnect(Some(format!("Write failed: {err}")));
                self.schedule_reconnect_backoff();
                return;
            }
            self.last_sent_scalar = out_val;
            self.last_scalar_sent_at = now;
        }

        // Optional breathing-synced linear actuator strokes (`LinearCmd`).
        if self.config.enable_linear_actuators
            && let Some((pos, dur_ms)) = self.pending_linear
            && now.saturating_duration_since(self.last_linear_sent_at)
                >= Duration::from_millis(INTIFACE_LINEAR_MIN_INTERVAL_MS)
        {
            self.pending_linear = None;
            // Scale stroke span cleanly by `max_intensity_cap` around midpoint `0.5`.
            let scaled_pos = (0.5 + (pos - 0.5) * cap).clamp(0.05, 0.95);
            let mut next_id = self.next_msg_id;
            let mut write_err: Option<std::io::Error> = None;
            let mut linear_scratch: Vec<(u32, u32, f32)> = Vec::new();
            if let Some(ws) = self.ws.as_mut() {
                for dev in self.devices.values() {
                    if dev.linear_indices.is_empty() {
                        continue;
                    }
                    let id = next_id;
                    next_id = next_id.wrapping_add(1).max(1);
                    linear_scratch.clear();
                    for &i in &dev.linear_indices {
                        linear_scratch.push((i, dur_ms, scaled_pos));
                    }
                    let packet = encode_linear_cmd(id, dev.device_index, &linear_scratch);
                    if let Err(err) = ws.send_text(&packet) {
                        write_err = Some(err);
                        break;
                    }
                }
            }
            self.next_msg_id = next_id;
            if let Some(err) = write_err {
                self.disconnect(Some(format!("Linear write failed: {err}")));
                self.schedule_reconnect_backoff();
                return;
            }
            self.last_linear_sent_at = now;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_intiface_worker(shared: Arc<SharedBridge>, rx: mpsc::Receiver<WorkerCmd>) {
    let mut rt = WorkerRuntime::new();
    rt.publish_status(&shared);

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            rt.disconnect(None);
            break;
        }

        // Priority fast-path: atomic emergency stop preempts all pending messages with 0ms delay!
        let epoch = shared.emergency_epoch.load(Ordering::SeqCst);
        if epoch != rt.last_seen_emergency_epoch {
            rt.last_seen_emergency_epoch = epoch;
            rt.send_stop_all_now();
            // Drain any stale queued motion commands behind the emergency stop.
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    WorkerCmd::Shutdown => {
                        rt.disconnect(None);
                        return;
                    }
                    WorkerCmd::UpdateConfig(cfg) => {
                        let endpoint_changed = cfg.endpoint != rt.config.endpoint
                            || cfg.allow_non_loopback != rt.config.allow_non_loopback;
                        rt.config = cfg.sanitized();
                        if !rt.config.enabled || endpoint_changed {
                            rt.disconnect(None);
                            rt.publish_status(&shared);
                        }
                    }
                    WorkerCmd::SetMuted(m) => {
                        rt.muted = m;
                        rt.publish_status(&shared);
                    }
                    _ => {}
                }
            }
            continue;
        }

        // When disabled, sleep patiently on the channel (zero CPU, zero sockets opened!).
        if !rt.config.enabled && rt.ws.is_none() {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(cmd) => {
                    rt.last_tick_at = Instant::now();
                    if !process_worker_cmd(&mut rt, &shared, cmd) {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }

        // Drain pending commands non-blockingly.
        while let Ok(cmd) = rx.try_recv() {
            if !process_worker_cmd(&mut rt, &shared, cmd) {
                return;
            }
        }

        let now = Instant::now();

        // Reconnect when enabled and currently disconnected.
        if rt.config.enabled && rt.ws.is_none() && now >= rt.next_reconnect_at {
            rt.try_connect(&shared);
        }

        // Poll incoming Buttplug server packets (short 20ms socket timeout keeps loop responsive).
        if let Some(ws) = rt.ws.as_mut() {
            match ws.try_recv_text() {
                Ok(Some(text)) => {
                    rt.handle_server_packet(&text, &shared);
                }
                Ok(None) => {}
                Err(err) => {
                    warn!(target: "comply::haptics", error = %err, "Intiface WebSocket disconnected");
                    rt.disconnect(Some(format!("Disconnected ({err})")));
                    rt.schedule_reconnect_backoff();
                    rt.publish_status(&shared);
                }
            }
        } else {
            thread::sleep(Duration::from_millis(25));
        }

        // Keepalive ping if server requires `MaxPingTime > 0`.
        if rt.handshake_complete && rt.max_ping_time_ms > 0 {
            let ping_interval = Duration::from_millis((rt.max_ping_time_ms / 2).max(100) as u64);
            if now.saturating_duration_since(rt.last_ping_sent) >= ping_interval {
                let id = rt.alloc_id();
                if let Some(ws) = rt.ws.as_mut()
                    && let Err(err) = ws.send_text(&encode_ping(id))
                {
                    warn!(target: "comply::haptics", error = %err, "Intiface ping failed");
                    rt.disconnect(Some(format!("Ping failed: {err}")));
                    rt.schedule_reconnect_backoff();
                    rt.publish_status(&shared);
                }
                rt.last_ping_sent = now;
            }
        }

        // Check emergency epoch again right before flushing actuator commands.
        let epoch_now = shared.emergency_epoch.load(Ordering::SeqCst);
        if epoch_now != rt.last_seen_emergency_epoch {
            rt.last_seen_emergency_epoch = epoch_now;
            rt.send_stop_all_now();
            continue;
        }

        rt.flush_actuators(Instant::now());
    }
}

/// Returns `false` if the worker should terminate cleanly.
#[cfg(not(target_arch = "wasm32"))]
fn process_worker_cmd(rt: &mut WorkerRuntime, shared: &SharedBridge, cmd: WorkerCmd) -> bool {
    match cmd {
        WorkerCmd::Shutdown => {
            rt.disconnect(None);
            return false;
        }
        WorkerCmd::EmergencyStopAll => {
            rt.send_stop_all_now();
        }
        WorkerCmd::SetMuted(muted) => {
            rt.muted = muted;
            if muted {
                rt.send_stop_all_now();
            }
            rt.publish_status(shared);
        }
        WorkerCmd::UpdateConfig(new_cfg) => {
            let clean = new_cfg.sanitized();
            let was_enabled = rt.config.enabled;
            let endpoint_changed = clean.endpoint != rt.config.endpoint
                || clean.allow_non_loopback != rt.config.allow_non_loopback;
            rt.config = clean;

            if !rt.config.enabled {
                if was_enabled || rt.ws.is_some() {
                    rt.disconnect(None);
                }
                rt.last_error = None;
                rt.publish_status(shared);
            } else if endpoint_changed || !was_enabled {
                if endpoint_changed {
                    rt.disconnect(None);
                }
                rt.reconnect_backoff_secs = 1;
                rt.next_reconnect_at = Instant::now();
                rt.publish_status(shared);
            }
        }
        WorkerCmd::StartScan => {
            if rt.handshake_complete && rt.ws.is_some() {
                let id = rt.alloc_id();
                if let Some(ws) = rt.ws.as_mut() {
                    if ws.send_text(&encode_start_scanning(id)).is_ok() {
                        rt.scanning = true;
                        rt.publish_status(shared);
                    }
                }
            }
        }
        WorkerCmd::SetContinuousScalar(val) => {
            rt.bypass_upward_slew = false;
            rt.continuous_scalar = if val.is_finite() {
                val.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        WorkerCmd::SetContinuousScalarAbrupt(val) => {
            rt.bypass_upward_slew = true;
            rt.continuous_scalar = if val.is_finite() {
                val.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        WorkerCmd::PulseScalar {
            intensity,
            duration_ms,
        } => {
            if intensity.is_finite() && intensity > 0.001 {
                rt.push_pulse(intensity, duration_ms);
            }
        }
        WorkerCmd::SetLinear {
            position,
            duration_ms,
        } => {
            if position.is_finite() {
                rt.pending_linear = Some((position.clamp(0.0, 1.0), duration_ms.clamp(80, 3_000)));
            }
        }
        WorkerCmd::TestPulse => {
            if rt.handshake_complete && !rt.muted {
                rt.push_pulse(
                    INTIFACE_TEST_PULSE_INTENSITY.min(rt.config.max_intensity_cap),
                    350,
                );
            }
        }
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ws_client::compute_ws_accept_key;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    pub(crate) struct MockButtplugServer {
        port: u16,
        received: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    }

    impl MockButtplugServer {
        pub(crate) fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock server");
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();

            let received = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let rec_clone = Arc::clone(&received);
            let stop_clone = Arc::clone(&stop);

            let join = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    if stop_clone.load(Ordering::Relaxed) || Instant::now() > deadline {
                        return;
                    }
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(30)));

                // 1. Read HTTP upgrade handshake & respond 101 Switching Protocols.
                let mut req_buf = Vec::new();
                let mut tmp = [0u8; 512];
                while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut tmp) {
                        Ok(0) => return,
                        Ok(n) => req_buf.extend_from_slice(&tmp[..n]),
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            if stop_clone.load(Ordering::Relaxed) {
                                return;
                            }
                        }
                        Err(_) => return,
                    }
                }
                let req_str = String::from_utf8_lossy(&req_buf);
                let key = req_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("sec-websocket-key")
                            .then(|| v.trim().to_string())
                    })
                    .unwrap_or_default();
                let accept = compute_ws_accept_key(&key);
                let resp = format!(
                    "HTTP/1.1 101 Switching Protocols\r\n\
                     Upgrade: websocket\r\n\
                     Connection: Upgrade\r\n\
                     Sec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();

                // 2. Read masked client frames & reply to Buttplug v3 handshake/list messages.
                while !stop_clone.load(Ordering::Relaxed) {
                    match read_client_text_frame(&mut stream) {
                        Ok(Some(msg)) => {
                            if let Ok(mut log) = rec_clone.lock() {
                                log.push(msg.clone());
                            }
                            if msg.contains("RequestServerInfo") {
                                let reply = r#"[{"ServerInfo":{"Id":1,"ServerName":"Mock Intiface","MessageVersion":3,"MaxPingTime":0}}]"#;
                                let _ = write_server_text_frame(&mut stream, reply);
                            } else if msg.contains("RequestDeviceList") {
                                let reply = r#"[{"DeviceList":{"Id":2,"Devices":[
                                    {"DeviceName":"Mock Vibe","DeviceIndex":0,"DeviceMessages":{
                                        "ScalarCmd":[{"Index":0,"StepCount":20,"ActuatorType":"Vibrate"}]
                                    }},
                                    {"DeviceName":"Mock Stroker","DeviceIndex":1,"DeviceMessages":{
                                        "LinearCmd":[{"Index":0,"StepCount":100,"ActuatorType":"Position"}]
                                    }}
                                ]}}]"#;
                                let _ = write_server_text_frame(&mut stream, reply);
                            }
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            });

            Self {
                port,
                received,
                stop,
                join: Some(join),
            }
        }

        pub(crate) fn url(&self) -> String {
            format!("ws://127.0.0.1:{}", self.port)
        }

        pub(crate) fn messages(&self) -> Vec<String> {
            self.received.lock().unwrap().clone()
        }
    }

    impl Drop for MockButtplugServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    fn write_server_text_frame(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
        let bytes = text.as_bytes();
        let mut frame = Vec::with_capacity(bytes.len() + 4);
        frame.push(0x81);
        if bytes.len() < 126 {
            frame.push(bytes.len() as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(bytes);
        stream.write_all(&frame)?;
        stream.flush()
    }

    fn read_client_text_frame(stream: &mut TcpStream) -> std::io::Result<Option<String>> {
        let mut hdr = [0u8; 2];
        match stream.read_exact(&mut hdr) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
        let opcode = hdr[0] & 0x0F;
        if opcode == 0x8 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "client closed",
            ));
        }
        let masked = (hdr[1] & 0x80) != 0;
        let mut len = (hdr[1] & 0x7F) as usize;
        if len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            len = u16::from_be_bytes(ext) as usize;
        }
        let mut mask = [0u8; 4];
        if masked {
            stream.read_exact(&mut mask)?;
        }
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload)?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        Ok(Some(String::from_utf8_lossy(&payload).into_owned()))
    }

    #[test]
    fn mock_intiface_server_verifies_handshake_cap_slew_linear_and_emergency_stop() {
        let server = MockButtplugServer::start();
        let bridge = IntifaceBridgeHandle::spawn();

        // While disabled, zero sockets open and state remains Disabled.
        assert_eq!(
            bridge.status_snapshot().state,
            IntifaceConnectionState::Disabled
        );
        assert!(server.messages().is_empty());

        // Enable pointing at our in-process loopback mock server with 0.50 intensity cap.
        bridge.update_config(IntifaceConfig {
            enabled: true,
            endpoint: server.url(),
            allow_non_loopback: false,
            max_intensity_cap: 0.50,
            max_slew_rate_per_sec: 4.0,
            drive_mode: IntifaceDriveMode::AudioAndBreath,
            enable_linear_actuators: true,
        });

        // Wait up to 1.5s for handshake + DeviceList discovery.
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            let st = bridge.status_snapshot();
            if st.state == IntifaceConnectionState::Connected && st.connected_device_count == 2 {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let status = bridge.status_snapshot();
        assert_eq!(
            status.state,
            IntifaceConnectionState::Connected,
            "unexpected status: {status:?}"
        );
        assert_eq!(status.connected_device_count, 2);
        assert!(status.device_summary.contains("Mock Vibe"));
        assert!(status.device_summary.contains("Mock Stroker"));

        // Send a 1.0 intensity request (must be clamped <= 0.50!) + a linear stroke.
        bridge.set_continuous_scalar(1.0);
        bridge.set_linear(0.90, 400);
        thread::sleep(Duration::from_millis(220));

        let msgs_mid = server.messages();
        let scalar_msgs: Vec<&String> = msgs_mid
            .iter()
            .filter(|m| m.contains("ScalarCmd"))
            .collect();
        let linear_msgs: Vec<&String> = msgs_mid
            .iter()
            .filter(|m| m.contains("LinearCmd"))
            .collect();
        assert!(
            !scalar_msgs.is_empty(),
            "expected ScalarCmd packets: {msgs_mid:?}"
        );
        assert!(
            !linear_msgs.is_empty(),
            "expected LinearCmd packets: {msgs_mid:?}"
        );
        // Verify BLE rate limiting (<= 20 Hz -> at most ~6 packets in 220ms).
        assert!(
            scalar_msgs.len() <= 7,
            "ScalarCmd exceeded 20 Hz BLE rate limit: {} packets",
            scalar_msgs.len()
        );
        // Verify intensity ceiling (every Scalar value must be <= 0.5000).
        for m in &scalar_msgs {
            assert!(
                !m.contains("\"Scalar\":0.6")
                    && !m.contains("\"Scalar\":0.7")
                    && !m.contains("\"Scalar\":0.8")
                    && !m.contains("\"Scalar\":0.9")
                    && !m.contains("\"Scalar\":1.0"),
                "ScalarCmd exceeded max_intensity_cap=0.50: {m}"
            );
        }

        // Trigger emergency stop -> must bypass throttling and emit StopAllDevices immediately!
        bridge.emergency_stop_all();
        thread::sleep(Duration::from_millis(100));
        let msgs_after = server.messages();
        assert!(
            msgs_after.iter().any(|m| m.contains("StopAllDevices")),
            "expected immediate StopAllDevices packet on emergency stop: {msgs_after:?}"
        );
    }

    #[test]
    fn non_loopback_endpoint_is_blocked_unless_explicitly_opted_in() {
        let cfg = IntifaceConfig {
            enabled: true,
            endpoint: "ws://192.168.1.50:12345".to_string(),
            allow_non_loopback: false,
            ..Default::default()
        };
        assert!(cfg.parse_endpoint().is_err());

        let mut opted_in = cfg.clone();
        opted_in.allow_non_loopback = true;
        let (host, port, _) = opted_in.parse_endpoint().expect("opt-in LAN allowed");
        assert_eq!(host, "192.168.1.50");
        assert_eq!(port, 12345);

        let loopback = IntifaceConfig::default();
        let (lh, lp, _) = loopback
            .parse_endpoint()
            .expect("default localhost allowed");
        assert_eq!(lh, "127.0.0.1");
        assert_eq!(lp, 12345);
    }

    #[test]
    fn conditioning_target_modes_produce_bounded_scalar_and_linear_curves() {
        let (s_ab, l_ab) = compute_intiface_conditioning_targets(
            IntifaceDriveMode::AudioAndBreath,
            0.8,
            0.5,
            0.5, // peak breath_wave = 1.0
            0.9,
            1.0,
        );
        assert!(s_ab > 0.5 && s_ab <= 1.0);
        assert!(l_ab.unwrap() > 0.75 && l_ab.unwrap() <= 0.85);

        let (s_sub, l_sub) = compute_intiface_conditioning_targets(
            IntifaceDriveMode::SubBassEnvelope,
            0.9,
            0.4,
            0.0,
            0.0,
            0.5,
        );
        assert!(s_sub > 0.3 && s_sub <= 0.5);
        assert!(l_sub.is_some());

        let (s_br, l_br) = compute_intiface_conditioning_targets(
            IntifaceDriveMode::BreathingWave,
            0.0,
            0.0,
            0.5,
            1.0,
            1.0,
        );
        assert!((s_br - 0.80).abs() < 0.02);
        assert!((l_br.unwrap() - 0.85).abs() < 0.02);

        let (s_sc, l_sc) = compute_intiface_conditioning_targets(
            IntifaceDriveMode::SidecarOnly,
            1.0,
            1.0,
            0.5,
            1.0,
            1.0,
        );
        assert_eq!(s_sc, 0.0);
        assert!(l_sc.is_none());
    }
}
