use std::collections::BTreeMap;
use std::time::Duration;

use comply_safety::{IntifaceConfig, IntifaceConnectionState, IntifaceStatusSnapshot};
use web_time::Instant;

use crate::buttplug::{
    BUTTPLUG_PROTOCOL_VERSION, ButtplugDevice, ButtplugServerMessage, encode_linear_cmd,
    encode_ping, encode_request_device_list, encode_request_server_info, encode_scalar_cmd,
    encode_start_scanning, encode_stop_all_devices, parse_server_messages,
};
use crate::intiface::{
    INTIFACE_LINEAR_MIN_INTERVAL_MS, INTIFACE_SCALAR_DEADBAND, INTIFACE_SCALAR_MIN_INTERVAL_MS,
    INTIFACE_TEST_PULSE_INTENSITY,
};

/// Cross-platform pure-Rust Buttplug v3 state machine used by the `wasm32` WebSocket bridge
/// and covered directly by native unit tests.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) struct ButtplugSessionController {
    pub config: IntifaceConfig,
    pub connected_transport: bool,
    pub handshake_complete: bool,
    next_msg_id: u32,
    server_name: Option<String>,
    max_ping_time_ms: u32,
    devices: BTreeMap<u32, ButtplugDevice>,
    scanning: bool,
    pub muted: bool,
    last_error: Option<String>,
    next_reconnect_at: Instant,
    reconnect_backoff_secs: u64,
    last_ping_sent: Instant,
    continuous_scalar: f32,
    bypass_upward_slew: bool,
    active_pulses: Vec<(f32, Instant)>,
    smoothed_scalar: f32,
    last_sent_scalar: f32,
    last_scalar_sent_at: Instant,
    last_tick_at: Instant,
    pending_linear: Option<(f32, u32)>,
    last_linear_sent_at: Instant,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
impl ButtplugSessionController {
    pub fn new(now: Instant) -> Self {
        Self {
            config: IntifaceConfig::default(),
            connected_transport: false,
            handshake_complete: false,
            next_msg_id: 1,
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
            active_pulses: Vec::new(),
            smoothed_scalar: 0.0,
            last_sent_scalar: 0.0,
            last_scalar_sent_at: now,
            last_tick_at: now,
            pending_linear: None,
            last_linear_sent_at: now,
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_msg_id;
        self.next_msg_id = self.next_msg_id.wrapping_add(1).max(1);
        id
    }

    /// Validates the configured endpoint using the workspace loopback safety guard and
    /// returns the normalized `ws://host:port/path` URL string.
    pub fn validate_endpoint(&self) -> Result<String, String> {
        let (host, port, path) = self.config.parse_endpoint()?;
        let formatted_host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host
        };
        Ok(format!("ws://{formatted_host}:{port}{path}"))
    }

    pub fn should_attempt_connect(&self, now: Instant) -> bool {
        self.config.enabled && !self.connected_transport && now >= self.next_reconnect_at
    }

    pub fn schedule_reconnect(&mut self, now: Instant, err_msg: String) {
        self.connected_transport = false;
        self.handshake_complete = false;
        self.server_name = None;
        self.scanning = false;
        self.devices.clear();
        self.continuous_scalar = 0.0;
        self.active_pulses.clear();
        self.smoothed_scalar = 0.0;
        self.last_sent_scalar = 0.0;
        self.pending_linear = None;
        self.last_error = Some(err_msg);

        let delay = self.reconnect_backoff_secs.clamp(1, 16);
        self.next_reconnect_at = now + Duration::from_secs(delay);
        self.reconnect_backoff_secs = (delay * 2).min(16);
    }

    pub fn on_transport_opened(&mut self, now: Instant) -> String {
        self.connected_transport = true;
        self.handshake_complete = false;
        self.last_error = None;
        self.last_ping_sent = now;
        self.last_tick_at = now;
        let id = self.alloc_id();
        encode_request_server_info(id, "COMPLY // VR")
    }

    /// Processes a raw JSON text frame from the Intiface server and returns `(outbound_msgs, status_dirty)`.
    pub fn on_server_text(&mut self, raw: &str, now: Instant) -> (Vec<String>, bool) {
        let messages = parse_server_messages(raw);
        let mut outbound = Vec::new();
        let mut status_dirty = false;

        for msg in messages {
            match msg {
                ButtplugServerMessage::ServerInfo {
                    server_name,
                    message_version,
                    max_ping_time_ms,
                } => {
                    if message_version < BUTTPLUG_PROTOCOL_VERSION {
                        self.last_error = Some(format!(
                            "Intiface Central protocol v{message_version} unsupported (requires Buttplug v{BUTTPLUG_PROTOCOL_VERSION})"
                        ));
                        self.handshake_complete = false;
                        status_dirty = true;
                        continue;
                    }
                    self.handshake_complete = true;
                    self.reconnect_backoff_secs = 1;
                    self.server_name = Some(server_name);
                    self.max_ping_time_ms = max_ping_time_ms;
                    self.last_error = None;
                    self.last_ping_sent = now;
                    status_dirty = true;

                    let req_id = self.alloc_id();
                    outbound.push(encode_request_device_list(req_id));
                }
                ButtplugServerMessage::DeviceList(devs) => {
                    self.devices.clear();
                    for dev in devs {
                        self.devices.insert(dev.device_index, dev);
                    }
                    status_dirty = true;
                }
                ButtplugServerMessage::DeviceAdded(dev) => {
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
                ButtplugServerMessage::Error { error_message, .. } => {
                    self.last_error = Some(error_message);
                    status_dirty = true;
                }
                ButtplugServerMessage::Ok { .. } => {}
            }
        }

        (outbound, status_dirty)
    }

    /// Applies updated configuration, returning `(disconnect_needed, stop_before_close)`.
    pub fn update_config(&mut self, cfg: IntifaceConfig, now: Instant) -> (bool, Option<String>) {
        let clean = cfg.sanitized();
        let was_enabled = self.config.enabled;
        let endpoint_changed = clean.endpoint != self.config.endpoint
            || clean.allow_non_loopback != self.config.allow_non_loopback;
        self.config = clean;

        if !self.config.enabled {
            let stop_msg = if self.connected_transport {
                self.emergency_stop_all(now)
            } else {
                None
            };
            let disconnect_needed = was_enabled || self.connected_transport;
            self.connected_transport = false;
            self.handshake_complete = false;
            self.server_name = None;
            self.devices.clear();
            self.scanning = false;
            self.continuous_scalar = 0.0;
            self.active_pulses.clear();
            self.smoothed_scalar = 0.0;
            self.last_sent_scalar = 0.0;
            self.pending_linear = None;
            self.last_error = None;
            (disconnect_needed, stop_msg)
        } else if endpoint_changed {
            let stop_msg = if self.connected_transport {
                self.emergency_stop_all(now)
            } else {
                None
            };
            self.connected_transport = false;
            self.handshake_complete = false;
            self.server_name = None;
            self.devices.clear();
            self.scanning = false;
            self.last_error = None;
            self.reconnect_backoff_secs = 1;
            self.next_reconnect_at = now;
            (true, stop_msg)
        } else if !was_enabled {
            self.reconnect_backoff_secs = 1;
            self.next_reconnect_at = now;
            self.last_error = None;
            (false, None)
        } else {
            (false, None)
        }
    }

    pub fn start_scan(&mut self) -> Option<String> {
        if self.handshake_complete && self.connected_transport {
            self.scanning = true;
            let id = self.alloc_id();
            Some(encode_start_scanning(id))
        } else {
            None
        }
    }

    pub fn test_pulse(&mut self, now: Instant) {
        if self.handshake_complete && !self.muted {
            self.push_pulse(
                INTIFACE_TEST_PULSE_INTENSITY.min(self.config.max_intensity_cap),
                350,
                now,
            );
        }
    }

    pub fn set_continuous_scalar(&mut self, intensity: f32) {
        self.bypass_upward_slew = false;
        if self.muted {
            self.continuous_scalar = 0.0;
            return;
        }
        self.continuous_scalar = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_continuous_scalar_abrupt(&mut self, intensity: f32) {
        self.bypass_upward_slew = true;
        if self.muted {
            self.continuous_scalar = 0.0;
            return;
        }
        self.continuous_scalar = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn pulse_scalar(&mut self, intensity: f32, duration_ms: u32, now: Instant) {
        if !self.muted && intensity.is_finite() && intensity > 0.001 {
            self.push_pulse(intensity, duration_ms, now);
        }
    }

    pub fn set_linear(&mut self, position: f32, duration_ms: u32) {
        if !self.muted && position.is_finite() {
            self.pending_linear = Some((position.clamp(0.0, 1.0), duration_ms.clamp(100, 4_000)));
        }
    }

    pub fn set_muted(&mut self, muted: bool, now: Instant) -> Option<String> {
        self.muted = muted;
        if muted {
            self.emergency_stop_all(now)
        } else {
            None
        }
    }

    /// Zeroes all actuators and returns `StopAllDevices` unconditionally (`0ms` throttle bypass).
    pub fn emergency_stop_all(&mut self, now: Instant) -> Option<String> {
        self.continuous_scalar = 0.0;
        self.bypass_upward_slew = false;
        self.active_pulses.clear();
        self.smoothed_scalar = 0.0;
        self.last_sent_scalar = 0.0;
        self.pending_linear = None;
        self.last_scalar_sent_at = now;
        self.last_linear_sent_at = now;

        if self.connected_transport {
            let id = self.alloc_id();
            Some(encode_stop_all_devices(id))
        } else {
            None
        }
    }

    fn push_pulse(&mut self, intensity: f32, duration_ms: u32, now: Instant) {
        self.active_pulses.retain(|&(_, exp)| exp > now);
        if self.active_pulses.len() >= 16 {
            self.active_pulses.remove(0);
        }
        let expires = now + Duration::from_millis(duration_ms.clamp(25, 2_500) as u64);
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

    /// Advances keepalive ping and throttled actuator outputs, returning outbound JSON packets.
    pub fn tick(&mut self, now: Instant) -> Vec<String> {
        let dt = now
            .saturating_duration_since(self.last_tick_at)
            .as_secs_f32()
            .clamp(0.001, 0.25);
        self.last_tick_at = now;

        if !self.handshake_complete || !self.connected_transport {
            return Vec::new();
        }

        let mut outbound = Vec::new();

        if self.max_ping_time_ms > 0 {
            let ping_interval = Duration::from_millis((self.max_ping_time_ms / 2).max(250) as u64);
            if now.saturating_duration_since(self.last_ping_sent) >= ping_interval {
                let id = self.alloc_id();
                outbound.push(encode_ping(id));
                self.last_ping_sent = now;
            }
        }

        if self.devices.is_empty() || self.muted {
            return outbound;
        }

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

        let scalar_due = now.saturating_duration_since(self.last_scalar_sent_at)
            >= Duration::from_millis(INTIFACE_SCALAR_MIN_INTERVAL_MS);
        let stopping_to_zero = self.smoothed_scalar <= 0.0005 && self.last_sent_scalar > 0.0005;
        let delta_enough =
            (self.smoothed_scalar - self.last_sent_scalar).abs() >= INTIFACE_SCALAR_DEADBAND;

        if stopping_to_zero || (scalar_due && delta_enough) {
            let out_val = if self.smoothed_scalar <= 0.0005 {
                0.0
            } else {
                self.smoothed_scalar.clamp(0.0, cap)
            };
            let device_indices: Vec<u32> = self
                .devices
                .values()
                .filter(|d| !d.scalar_actuators.is_empty())
                .map(|d| d.device_index)
                .collect();
            for dev_idx in device_indices {
                let id = self.alloc_id();
                if let Some(dev) = self.devices.get(&dev_idx) {
                    let scalars: Vec<(u32, f32, &str)> = dev
                        .scalar_actuators
                        .iter()
                        .map(|a| (a.index, out_val, a.actuator_type.as_str()))
                        .collect();
                    outbound.push(encode_scalar_cmd(id, dev_idx, &scalars));
                }
            }
            self.last_sent_scalar = out_val;
            self.last_scalar_sent_at = now;
        }

        if self.config.enable_linear_actuators
            && let Some((pos, dur_ms)) = self.pending_linear
            && now.saturating_duration_since(self.last_linear_sent_at)
                >= Duration::from_millis(INTIFACE_LINEAR_MIN_INTERVAL_MS)
        {
            self.pending_linear = None;
            let scaled_pos = (0.5 + (pos - 0.5) * cap).clamp(0.05, 0.95);
            let linear_devs: Vec<(u32, Vec<u32>)> = self
                .devices
                .values()
                .filter(|d| !d.linear_indices.is_empty())
                .map(|d| (d.device_index, d.linear_indices.clone()))
                .collect();
            for (dev_idx, indices) in linear_devs {
                let id = self.alloc_id();
                let vectors: Vec<(u32, u32, f32)> = indices
                    .iter()
                    .map(|&idx| (idx, dur_ms, scaled_pos))
                    .collect();
                outbound.push(encode_linear_cmd(id, dev_idx, &vectors));
            }
            self.last_linear_sent_at = now;
        }

        outbound
    }

    pub fn build_status_snapshot(&self) -> IntifaceStatusSnapshot {
        let state = if !self.config.enabled {
            IntifaceConnectionState::Disabled
        } else if self.connected_transport && self.handshake_complete {
            IntifaceConnectionState::Connected
        } else if self.connected_transport {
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

        IntifaceStatusSnapshot {
            state,
            server_name: self.server_name.clone(),
            connected_device_count: self.devices.len(),
            device_summary,
            scanning: self.scanning,
            muted_for_session: self.muted,
            last_error: self.last_error.clone(),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_bridge {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use comply_safety::{IntifaceConfig, IntifaceDriveMode, IntifaceStatusSnapshot};
    use tracing::{debug, info, warn};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_time::Instant;

    use super::ButtplugSessionController;

    enum WebWsEvent {
        Opened(u64),
        Text(u64, String),
        Error(u64),
        Closed(u64, u16, String),
    }

    struct ActiveWebWs {
        ws: web_sys::WebSocket,
        _onopen: Closure<dyn FnMut(web_sys::Event)>,
        _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
        _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
        _onclose: Closure<dyn FnMut(web_sys::CloseEvent)>,
    }

    thread_local! {
        static ACTIVE_WEB_WS: RefCell<Option<ActiveWebWs>> = const { RefCell::new(None) };
    }

    struct WebIntifaceInner {
        controller: ButtplugSessionController,
        inbound: Vec<WebWsEvent>,
        next_conn_id: u64,
        active_conn_id: Option<u64>,
        status: IntifaceStatusSnapshot,
    }

    pub(crate) struct WebIntifaceRuntime {
        inner: Arc<Mutex<WebIntifaceInner>>,
        status_version: AtomicU64,
        enabled: AtomicBool,
        sidecar_only: AtomicBool,
        muted: AtomicBool,
    }

    impl WebIntifaceRuntime {
        pub fn new() -> Self {
            let now = Instant::now();
            let controller = ButtplugSessionController::new(now);
            let status = controller.build_status_snapshot();
            Self {
                inner: Arc::new(Mutex::new(WebIntifaceInner {
                    controller,
                    inbound: Vec::new(),
                    next_conn_id: 1,
                    active_conn_id: None,
                    status,
                })),
                status_version: AtomicU64::new(0),
                enabled: AtomicBool::new(false),
                sidecar_only: AtomicBool::new(false),
                muted: AtomicBool::new(false),
            }
        }

        fn send_raw_now(msg: &str) {
            ACTIVE_WEB_WS.with(|slot| {
                if let Some(active) = slot.borrow().as_ref()
                    && active.ws.ready_state() == web_sys::WebSocket::OPEN
                    && let Err(err) = active.ws.send_with_str(msg)
                {
                    debug!(
                        target: "comply::haptics",
                        ?err,
                        "Web Intiface WebSocket send failed"
                    );
                }
            });
        }

        fn close_socket_now() {
            let active = ACTIVE_WEB_WS.with(|slot| slot.borrow_mut().take());
            if let Some(active) = active {
                active.ws.set_onopen(None);
                active.ws.set_onmessage(None);
                active.ws.set_onerror(None);
                active.ws.set_onclose(None);
                let _ = active.ws.close();
            }
        }

        fn is_https_page() -> bool {
            web_sys::window()
                .and_then(|w| w.location().protocol().ok())
                .is_some_and(|p| p.eq_ignore_ascii_case("https:"))
        }

        fn format_connect_error(base: &str) -> String {
            if Self::is_https_page() {
                format!(
                    "{base} — ensure Intiface Central is running locally (Chromium/Firefox allow ws://127.0.0.1 from https://; Safari requires local http://localhost)"
                )
            } else {
                format!("{base} — waiting for Intiface Central on local WebSocket")
            }
        }

        fn refresh_status_locked(&self, inner: &mut WebIntifaceInner, force_bump: bool) {
            let latest = inner.controller.build_status_snapshot();
            if force_bump || inner.status != latest {
                inner.status = latest;
                self.status_version.fetch_add(1, Ordering::Release);
            }
        }

        pub fn is_enabled(&self) -> bool {
            self.enabled.load(Ordering::Acquire)
        }

        pub fn is_sidecar_only(&self) -> bool {
            self.sidecar_only.load(Ordering::Acquire)
        }

        pub fn is_muted(&self) -> bool {
            self.muted.load(Ordering::Relaxed)
        }

        pub fn status_version(&self) -> u64 {
            self.status_version.load(Ordering::Acquire)
        }

        pub fn status_snapshot(&self) -> IntifaceStatusSnapshot {
            self.inner
                .lock()
                .map(|g| g.status.clone())
                .unwrap_or_default()
        }

        pub fn update_config(&self, cfg: IntifaceConfig) {
            self.enabled.store(cfg.enabled, Ordering::Release);
            self.sidecar_only.store(
                cfg.drive_mode == IntifaceDriveMode::SidecarOnly,
                Ordering::Release,
            );

            let (disconnect_needed, stop_msg) = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let (disconnect_needed, stop_msg) =
                    inner.controller.update_config(cfg, Instant::now());
                if disconnect_needed {
                    inner.active_conn_id = None;
                    inner.inbound.clear();
                }
                self.refresh_status_locked(&mut inner, false);
                (disconnect_needed, stop_msg)
            };

            if let Some(msg) = stop_msg {
                Self::send_raw_now(&msg);
            }
            if disconnect_needed {
                Self::close_socket_now();
            }
        }

        pub fn start_scan(&self) {
            let scan_msg = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let msg = inner.controller.start_scan();
                self.refresh_status_locked(&mut inner, false);
                msg
            };
            if let Some(msg) = scan_msg {
                Self::send_raw_now(&msg);
            }
        }

        pub fn send_test_pulse(&self) {
            if let Ok(mut inner) = self.inner.lock() {
                inner.controller.test_pulse(Instant::now());
            }
        }

        pub fn set_continuous_scalar(&self, intensity: f32) {
            if self.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut inner) = self.inner.lock() {
                inner.controller.set_continuous_scalar(intensity);
            }
        }

        pub fn set_continuous_scalar_abrupt(&self, intensity: f32) {
            if self.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut inner) = self.inner.lock() {
                inner.controller.set_continuous_scalar_abrupt(intensity);
            }
        }

        pub fn pulse_scalar(&self, intensity: f32, duration_ms: u32) {
            if self.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut inner) = self.inner.lock() {
                inner
                    .controller
                    .pulse_scalar(intensity, duration_ms, Instant::now());
            }
        }

        pub fn set_linear(&self, position: f32, duration_ms: u32) {
            if self.muted.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut inner) = self.inner.lock() {
                inner.controller.set_linear(position, duration_ms);
            }
        }

        pub fn set_muted(&self, muted: bool) {
            self.muted.store(muted, Ordering::SeqCst);
            let stop_msg = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let msg = inner.controller.set_muted(muted, Instant::now());
                self.refresh_status_locked(&mut inner, false);
                msg
            };
            if let Some(msg) = stop_msg {
                Self::send_raw_now(&msg);
            }
        }

        /// Immediately preempts active pulses and transmits `StopAllDevices` over WebSocket (`0ms`).
        pub fn emergency_stop_all(&self) {
            let stop_msg = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let msg = inner.controller.emergency_stop_all(Instant::now());
                self.refresh_status_locked(&mut inner, false);
                msg
            };
            if let Some(msg) = stop_msg {
                Self::send_raw_now(&msg);
            }
        }

        /// Polls queued browser WebSocket callbacks, initiates reconnects if due, and flushes commands.
        pub fn poll(&self) {
            let now = Instant::now();
            let mut outbound: Vec<String> = Vec::new();
            let mut should_close_socket = false;
            let mut url_to_open: Option<(u64, String)> = None;

            {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };

                let events: Vec<WebWsEvent> = inner.inbound.drain(..).collect();
                for ev in events {
                    match ev {
                        WebWsEvent::Opened(id) if inner.active_conn_id == Some(id) => {
                            info!(
                                target: "comply::haptics",
                                endpoint = %inner.controller.config.endpoint,
                                "Browser WebSocket opened to Intiface Central; sending RequestServerInfo"
                            );
                            let req = inner.controller.on_transport_opened(now);
                            outbound.push(req);
                        }
                        WebWsEvent::Text(id, raw) if inner.active_conn_id == Some(id) => {
                            let (mut replies, _) = inner.controller.on_server_text(&raw, now);
                            outbound.append(&mut replies);
                        }
                        WebWsEvent::Error(id) if inner.active_conn_id == Some(id) => {
                            warn!(
                                target: "comply::haptics",
                                endpoint = %inner.controller.config.endpoint,
                                "Browser Intiface WebSocket error"
                            );
                            inner.active_conn_id = None;
                            should_close_socket = true;
                            inner.controller.schedule_reconnect(
                                now,
                                Self::format_connect_error("WebSocket connection error"),
                            );
                        }
                        WebWsEvent::Closed(id, code, reason)
                            if inner.active_conn_id == Some(id) =>
                        {
                            debug!(
                                target: "comply::haptics",
                                code,
                                %reason,
                                "Browser Intiface WebSocket closed"
                            );
                            inner.active_conn_id = None;
                            should_close_socket = true;
                            let detail = if reason.is_empty() {
                                format!("Disconnected (code {code})")
                            } else {
                                format!("Disconnected (code {code}: {reason})")
                            };
                            inner
                                .controller
                                .schedule_reconnect(now, Self::format_connect_error(&detail));
                        }
                        _ => {}
                    }
                }

                if !should_close_socket
                    && inner.active_conn_id.is_none()
                    && inner.controller.should_attempt_connect(now)
                {
                    match inner.controller.validate_endpoint() {
                        Ok(url) => {
                            let conn_id = inner.next_conn_id;
                            inner.next_conn_id = inner.next_conn_id.wrapping_add(1).max(1);
                            inner.active_conn_id = Some(conn_id);
                            inner.controller.connected_transport = true;
                            inner.controller.handshake_complete = false;
                            url_to_open = Some((conn_id, url));
                        }
                        Err(err) => {
                            warn!(target: "comply::haptics", error = %err, "Rejected Web Intiface endpoint");
                            inner.controller.schedule_reconnect(now, err);
                        }
                    }
                }

                let mut ticked = inner.controller.tick(now);
                outbound.append(&mut ticked);
                self.refresh_status_locked(&mut inner, false);
            }

            if should_close_socket {
                Self::close_socket_now();
            }

            if let Some((conn_id, url)) = url_to_open {
                Self::close_socket_now();
                match web_sys::WebSocket::new(&url) {
                    Ok(ws) => {
                        let inner_open = Arc::clone(&self.inner);
                        let onopen = Closure::wrap(Box::new(move |_ev: web_sys::Event| {
                            if let Ok(mut inner) = inner_open.lock() {
                                inner.inbound.push(WebWsEvent::Opened(conn_id));
                            }
                        })
                            as Box<dyn FnMut(web_sys::Event)>);

                        let inner_msg = Arc::clone(&self.inner);
                        let onmessage = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
                            if let Some(txt) = ev.data().as_string()
                                && let Ok(mut inner) = inner_msg.lock()
                            {
                                inner.inbound.push(WebWsEvent::Text(conn_id, txt));
                            }
                        })
                            as Box<dyn FnMut(web_sys::MessageEvent)>);

                        let inner_err = Arc::clone(&self.inner);
                        let onerror = Closure::wrap(Box::new(move |_ev: web_sys::ErrorEvent| {
                            if let Ok(mut inner) = inner_err.lock() {
                                inner.inbound.push(WebWsEvent::Error(conn_id));
                            }
                        })
                            as Box<dyn FnMut(web_sys::ErrorEvent)>);

                        let inner_close = Arc::clone(&self.inner);
                        let onclose = Closure::wrap(Box::new(move |ev: web_sys::CloseEvent| {
                            if let Ok(mut inner) = inner_close.lock() {
                                inner.inbound.push(WebWsEvent::Closed(
                                    conn_id,
                                    ev.code(),
                                    ev.reason(),
                                ));
                            }
                        })
                            as Box<dyn FnMut(web_sys::CloseEvent)>);

                        ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));
                        ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
                        ws.set_onerror(Some(onerror.as_ref().unchecked_ref()));
                        ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));

                        ACTIVE_WEB_WS.with(|slot| {
                            *slot.borrow_mut() = Some(ActiveWebWs {
                                ws,
                                _onopen: onopen,
                                _onmessage: onmessage,
                                _onerror: onerror,
                                _onclose: onclose,
                            });
                        });
                    }
                    Err(err) => {
                        warn!(target: "comply::haptics", ?err, "Failed creating browser WebSocket");
                        if let Ok(mut inner) = self.inner.lock() {
                            if inner.active_conn_id == Some(conn_id) {
                                inner.active_conn_id = None;
                            }
                            inner.controller.schedule_reconnect(
                                Instant::now(),
                                Self::format_connect_error("WebSocket blocked or failed"),
                            );
                            self.refresh_status_locked(&mut inner, false);
                        }
                    }
                }
            }

            for msg in outbound {
                Self::send_raw_now(&msg);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) use wasm_bridge::WebIntifaceRuntime;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_loopback_endpoint_before_opening_websocket() {
        let mut ctrl = ButtplugSessionController::new(Instant::now());
        ctrl.config.enabled = true;
        ctrl.config.endpoint = "ws://192.168.1.50:12345".to_string();
        ctrl.config.allow_non_loopback = false;

        let res = ctrl.validate_endpoint();
        assert!(res.is_err(), "non-loopback WebSocket host must be blocked");

        ctrl.config.endpoint = "ws://127.0.0.1:12345".to_string();
        let ok = ctrl.validate_endpoint().expect("loopback endpoint allowed");
        assert_eq!(ok, "ws://127.0.0.1:12345/");
    }

    #[test]
    fn buttplug_v3_handshake_and_device_discovery_roundtrip() {
        let t0 = Instant::now();
        let mut ctrl = ButtplugSessionController::new(t0);
        ctrl.update_config(
            IntifaceConfig {
                enabled: true,
                ..Default::default()
            },
            t0,
        );

        let open_msg = ctrl.on_transport_opened(t0);
        assert!(open_msg.contains("RequestServerInfo"));
        assert_eq!(
            ctrl.build_status_snapshot().state,
            IntifaceConnectionState::Connecting
        );

        let server_info = r#"[{"ServerInfo":{"Id":1,"ServerName":"Intiface Central","MessageVersion":3,"MaxPingTime":1000}}]"#;
        let (outbound, dirty) = ctrl.on_server_text(server_info, t0);
        assert!(dirty);
        assert_eq!(outbound.len(), 1);
        assert!(outbound[0].contains("RequestDeviceList"));

        let device_list = r#"[{"DeviceList":{"Id":2,"Devices":[{"DeviceIndex":0,"DeviceName":"Hush 2","DeviceMessages":{"ScalarCmd":[{"StepCount":20,"FeatureDescriptor":"Vibrator","ActuatorType":"Vibrate"}],"LinearCmd":[{"StepCount":100,"FeatureDescriptor":"Stroke","ActuatorType":"Position"}]}}]}}]"#;
        let (_, dirty2) = ctrl.on_server_text(device_list, t0);
        assert!(dirty2);

        let snap = ctrl.build_status_snapshot();
        assert_eq!(snap.state, IntifaceConnectionState::Connected);
        assert_eq!(snap.server_name.as_deref(), Some("Intiface Central"));
        assert_eq!(snap.connected_device_count, 1);
        assert!(snap.device_summary.contains("Hush 2"));
    }

    #[test]
    fn scalar_throttling_deadband_slew_cap_and_test_pulse() {
        let mut t = Instant::now();
        let mut ctrl = ButtplugSessionController::new(t);
        ctrl.update_config(
            IntifaceConfig {
                enabled: true,
                max_intensity_cap: 0.40,
                max_slew_rate_per_sec: 1.0,
                ..Default::default()
            },
            t,
        );
        let _ = ctrl.on_transport_opened(t);
        let server_info = r#"[{"ServerInfo":{"Id":1,"ServerName":"Intiface","MessageVersion":3,"MaxPingTime":0}}]"#;
        let _ = ctrl.on_server_text(server_info, t);
        let device_list = r#"[{"DeviceList":{"Id":2,"Devices":[{"DeviceIndex":0,"DeviceName":"Lovense","DeviceMessages":{"ScalarCmd":[{"StepCount":20,"FeatureDescriptor":"Vibrate","ActuatorType":"Vibrate"}]}}]}}]"#;
        let _ = ctrl.on_server_text(device_list, t);

        // Request 1.0 continuously, must be slew-limited (1.0/s * 0.1s = 0.10) and strictly capped at 0.40.
        ctrl.set_continuous_scalar(1.0);
        t += Duration::from_millis(100);
        let msgs1 = ctrl.tick(t);
        assert_eq!(msgs1.len(), 1);
        assert!(
            msgs1[0].contains("0.1000"),
            "slew clamp check: {}",
            msgs1[0]
        );

        // Within 50ms BLE interval -> throttled (0 packets emitted).
        t += Duration::from_millis(20);
        let msgs_throttled = ctrl.tick(t);
        assert!(
            msgs_throttled.is_empty(),
            "must throttle below 50ms BLE cadence"
        );

        // Advance >= 50ms repeatedly until capped at 0.40.
        for _ in 0..8 {
            t += Duration::from_millis(100);
            let _ = ctrl.tick(t);
        }
        assert!(
            (ctrl.last_sent_scalar - 0.40).abs() <= 0.001,
            "scalar must cap at max_intensity_cap=0.40, got {}",
            ctrl.last_sent_scalar
        );

        // Tiny change within 0.015 deadband -> ignored.
        ctrl.set_continuous_scalar(0.39);
        t += Duration::from_millis(100);
        let msgs_deadband = ctrl.tick(t);
        assert!(msgs_deadband.is_empty());

        // Test pulse works and obeys cap.
        ctrl.set_continuous_scalar(0.0);
        t += Duration::from_millis(100);
        let msgs_zero = ctrl.tick(t);
        assert!(msgs_zero.iter().any(|m| m.contains("0.0000")));

        ctrl.test_pulse(t);
        t += Duration::from_millis(250);
        let msgs_pulse = ctrl.tick(t);
        assert_eq!(msgs_pulse.len(), 1);
        assert!(
            msgs_pulse[0].contains("0.2500"),
            "expected 25% TestPulse: {}",
            msgs_pulse[0]
        );
    }

    #[test]
    fn emergency_stop_all_bypasses_throttle_and_clears_all_actuators() {
        let mut t = Instant::now();
        let mut ctrl = ButtplugSessionController::new(t);
        ctrl.update_config(
            IntifaceConfig {
                enabled: true,
                max_intensity_cap: 0.75,
                max_slew_rate_per_sec: 4.0,
                ..Default::default()
            },
            t,
        );
        let _ = ctrl.on_transport_opened(t);
        let server_info = r#"[{"ServerInfo":{"Id":1,"ServerName":"Intiface","MessageVersion":3,"MaxPingTime":0}}]"#;
        let _ = ctrl.on_server_text(server_info, t);
        let device_list = r#"[{"DeviceList":{"Id":2,"Devices":[{"DeviceIndex":0,"DeviceName":"Handy","DeviceMessages":{"ScalarCmd":[{"StepCount":20,"FeatureDescriptor":"Vib","ActuatorType":"Vibrate"}],"LinearCmd":[{"StepCount":100,"FeatureDescriptor":"Stroke","ActuatorType":"Position"}]}}]}}]"#;
        let _ = ctrl.on_server_text(device_list, t);

        ctrl.set_continuous_scalar(0.60);
        ctrl.set_linear(0.90, 400);
        t += Duration::from_millis(350);
        let msgs = ctrl.tick(t);
        assert_eq!(msgs.len(), 2);

        // Fire emergency stop ONLY 1ms later -> bypasses every throttle and emits StopAllDevices.
        t += Duration::from_millis(1);
        let stop = ctrl
            .emergency_stop_all(t)
            .expect("StopAllDevices must emit unconditionally when connected");
        assert!(stop.contains("StopAllDevices"));
        assert_eq!(ctrl.last_sent_scalar, 0.0);

        t += Duration::from_millis(100);
        let post_stop = ctrl.tick(t);
        assert!(
            post_stop.is_empty(),
            "all pending scalars/linear must be cleared"
        );
    }

    #[test]
    fn linear_cmd_respects_cap_and_300ms_throttle() {
        let mut t = Instant::now();
        let mut ctrl = ButtplugSessionController::new(t);
        ctrl.update_config(
            IntifaceConfig {
                enabled: true,
                max_intensity_cap: 0.50,
                enable_linear_actuators: true,
                ..Default::default()
            },
            t,
        );
        let _ = ctrl.on_transport_opened(t);
        let _ = ctrl.on_server_text(
            r#"[{"ServerInfo":{"Id":1,"ServerName":"Intiface","MessageVersion":3,"MaxPingTime":0}}]"#,
            t,
        );
        let _ = ctrl.on_server_text(
            r#"[{"DeviceList":{"Id":2,"Devices":[{"DeviceIndex":1,"DeviceName":"Stroker","DeviceMessages":{"LinearCmd":[{"StepCount":100,"FeatureDescriptor":"Stroke","ActuatorType":"Position"}]}}]}}]"#,
            t,
        );

        // Before 300ms -> held in pending_linear.
        ctrl.set_linear(1.0, 400);
        t += Duration::from_millis(100);
        assert!(ctrl.tick(t).is_empty());

        // At 320ms -> emitted, scaled around midpoint 0.5 by cap 0.50 -> 0.5 + (1.0 - 0.5)*0.5 = 0.75.
        t += Duration::from_millis(220);
        let msgs = ctrl.tick(t);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].contains("LinearCmd"));
        assert!(
            msgs[0].contains("0.7500"),
            "linear stroke must scale by cap: {}",
            msgs[0]
        );
    }

    #[test]
    fn abrupt_scalar_bypasses_slew_while_respecting_cap_and_emergency_stop() {
        let mut t = Instant::now();
        let mut ctrl = ButtplugSessionController::new(t);
        ctrl.update_config(
            IntifaceConfig {
                enabled: true,
                max_intensity_cap: 0.45,
                max_slew_rate_per_sec: 0.5,
                ..Default::default()
            },
            t,
        );
        let _ = ctrl.on_transport_opened(t);
        let _ = ctrl.on_server_text(
            r#"[{"ServerInfo":{"Id":1,"ServerName":"Intiface","MessageVersion":3,"MaxPingTime":0}}]"#,
            t,
        );
        let _ = ctrl.on_server_text(
            r#"[{"DeviceList":{"Id":2,"Devices":[{"DeviceIndex":0,"DeviceName":"PulseDev","DeviceMessages":{"ScalarCmd":[{"StepCount":20,"FeatureDescriptor":"Vib","ActuatorType":"Vibrate"}]}}]}}]"#,
            t,
        );

        ctrl.set_continuous_scalar_abrupt(1.0);
        t += Duration::from_millis(60);
        let msgs = ctrl.tick(t);
        assert_eq!(msgs.len(), 1);
        assert!(
            msgs[0].contains("0.4500"),
            "abrupt onset must clamp at max_intensity_cap=0.45: {}",
            msgs[0]
        );

        let stop = ctrl
            .emergency_stop_all(t)
            .expect("StopAllDevices must emit");
        assert!(stop.contains("StopAllDevices"));
        assert!(!ctrl.bypass_upward_slew);
    }
}
