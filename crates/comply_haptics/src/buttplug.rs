use std::collections::BTreeMap;

/// Supported Buttplug protocol specification version spoken with Intiface Central.
pub const BUTTPLUG_PROTOCOL_VERSION: u32 = 3;

/// Descriptor for a single scalar actuator on a Buttplug v3 device (`Vibrate`, `Rotate`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalarActuator {
    pub index: u32,
    pub actuator_type: String,
    pub step_count: u32,
}

/// Connected Intiface Central hardware device discovered via `DeviceList` / `DeviceAdded`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtplugDevice {
    pub device_index: u32,
    pub device_name: String,
    pub scalar_actuators: Vec<ScalarActuator>,
    pub linear_indices: Vec<u32>,
}

impl ButtplugDevice {
    pub fn capability_tag(&self) -> &'static str {
        match (
            !self.scalar_actuators.is_empty(),
            !self.linear_indices.is_empty(),
        ) {
            (true, true) => "Scalar+Linear",
            (true, false) => "Scalar",
            (false, true) => "Linear",
            (false, false) => "Sensor",
        }
    }
}

/// Decoded inbound message from an Intiface Central Buttplug v3 server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtplugServerMessage {
    ServerInfo {
        server_name: String,
        message_version: u32,
        max_ping_time_ms: u32,
    },
    Ok {
        id: u32,
    },
    Error {
        id: u32,
        error_message: String,
        error_code: u32,
    },
    DeviceList(Vec<ButtplugDevice>),
    DeviceAdded(ButtplugDevice),
    DeviceRemoved {
        device_index: u32,
    },
    ScanningFinished,
}

// -----------------------------------------------------------------------------
// Outbound Buttplug v3 JSON Encoders (Zero External Crates)
// -----------------------------------------------------------------------------

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn encode_request_server_info(id: u32, client_name: &str) -> String {
    format!(
        r#"[{{"RequestServerInfo":{{"Id":{id},"ClientName":{},"MessageVersion":{BUTTPLUG_PROTOCOL_VERSION}}}}}]"#,
        escape_json_str(client_name)
    )
}

pub fn encode_request_device_list(id: u32) -> String {
    format!(r#"[{{"RequestDeviceList":{{"Id":{id}}}}}]"#)
}

pub fn encode_start_scanning(id: u32) -> String {
    format!(r#"[{{"StartScanning":{{"Id":{id}}}}}]"#)
}

pub fn encode_stop_scanning(id: u32) -> String {
    format!(r#"[{{"StopScanning":{{"Id":{id}}}}}]"#)
}

pub fn encode_ping(id: u32) -> String {
    format!(r#"[{{"Ping":{{"Id":{id}}}}}]"#)
}

pub fn encode_stop_all_devices(id: u32) -> String {
    format!(r#"[{{"StopAllDevices":{{"Id":{id}}}}}]"#)
}

/// Encodes a Buttplug v3 `ScalarCmd` targeting one or more actuators on `device_index`.
pub fn encode_scalar_cmd(id: u32, device_index: u32, scalars: &[(u32, f32, &str)]) -> String {
    let mut entries = String::new();
    for (i, &(index, scalar, actuator_type)) in scalars.iter().enumerate() {
        if i > 0 {
            entries.push(',');
        }
        let clamped = if scalar.is_finite() {
            scalar.clamp(0.0, 1.0)
        } else {
            0.0
        };
        entries.push_str(&format!(
            r#"{{"Index":{index},"Scalar":{clamped:.4},"ActuatorType":{}}}"#,
            escape_json_str(actuator_type)
        ));
    }
    format!(r#"[{{"ScalarCmd":{{"Id":{id},"DeviceIndex":{device_index},"Scalars":[{entries}]}}}}]"#)
}

/// Encodes a Buttplug v3 `LinearCmd` targeting linear actuators (`(index, duration_ms, position_0_1)`).
pub fn encode_linear_cmd(id: u32, device_index: u32, vectors: &[(u32, u32, f32)]) -> String {
    let mut entries = String::new();
    for (i, &(index, duration_ms, position)) in vectors.iter().enumerate() {
        if i > 0 {
            entries.push(',');
        }
        let pos = if position.is_finite() {
            position.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let dur = duration_ms.clamp(50, 5_000);
        entries.push_str(&format!(
            r#"{{"Index":{index},"Duration":{dur},"Position":{pos:.4}}}"#
        ));
    }
    format!(r#"[{{"LinearCmd":{{"Id":{id},"DeviceIndex":{device_index},"Vectors":[{entries}]}}}}]"#)
}

// -----------------------------------------------------------------------------
// Inbound Buttplug v3 JSON Parser (Minimal Safe Recursive-Descent JSON)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum JsonVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    fn as_obj(&self) -> Option<&BTreeMap<String, JsonVal>> {
        match self {
            Self::Obj(m) => Some(m),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Arr(v) => Some(v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Num(n) if n.is_finite() && *n >= 0.0 => Some(n.round() as u32),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_val(&mut self, depth: u8) -> Option<JsonVal> {
        if depth > 24 {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'{' => self.parse_obj(depth + 1),
            b'[' => self.parse_arr(depth + 1),
            b'"' => self.parse_str().map(JsonVal::Str),
            b't' => self.eat(b"true").then_some(JsonVal::Bool(true)),
            b'f' => self.eat(b"false").then_some(JsonVal::Bool(false)),
            b'n' => self.eat(b"null").then_some(JsonVal::Null),
            b'-' | b'0'..=b'9' => self.parse_num().map(JsonVal::Num),
            _ => None,
        }
    }

    fn eat(&mut self, lit: &[u8]) -> bool {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn parse_str(&mut self) -> Option<String> {
        if self.peek()? != b'"' {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self.bytes.get(self.pos..self.pos + 4)?;
                            self.pos += 4;
                            let code = std::str::from_utf8(hex)
                                .ok()
                                .and_then(|s| u32::from_str_radix(s, 16).ok())
                                .and_then(char::from_u32)
                                .unwrap_or('\u{FFFD}');
                            out.push(code);
                        }
                        other => out.push(other as char),
                    }
                }
                _ => {
                    // Preserve UTF-8 multi-byte sequences cleanly.
                    let start = self.pos - 1;
                    let s = std::str::from_utf8(&self.bytes[start..]).ok()?;
                    let ch = s.chars().next()?;
                    out.push(ch);
                    self.pos = start + ch.len_utf8();
                }
            }
        }
        None
    }

    fn parse_num(&mut self) -> Option<f64> {
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                self.pos += 1;
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }

    fn parse_arr(&mut self, depth: u8) -> Option<JsonVal> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.peek()? == b']' {
                self.pos += 1;
                return Some(JsonVal::Arr(items));
            }
            items.push(self.parse_val(depth)?);
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(JsonVal::Arr(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_obj(&mut self, depth: u8) -> Option<JsonVal> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek()? == b'}' {
                self.pos += 1;
                return Some(JsonVal::Obj(map));
            }
            let key = self.parse_str()?;
            self.skip_ws();
            if self.peek()? != b':' {
                return None;
            }
            self.pos += 1;
            let val = self.parse_val(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(JsonVal::Obj(map));
                }
                _ => return None,
            }
        }
    }
}

fn parse_device_obj(obj: &BTreeMap<String, JsonVal>) -> Option<ButtplugDevice> {
    let device_index = obj.get("DeviceIndex")?.as_u32()?;
    let device_name = obj
        .get("DeviceDisplayName")
        .and_then(JsonVal::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| obj.get("DeviceName").and_then(JsonVal::as_str))
        .unwrap_or("Unnamed Haptic Device")
        .to_string();

    let mut scalar_actuators = Vec::new();
    let mut linear_indices = Vec::new();

    if let Some(msgs) = obj.get("DeviceMessages").and_then(JsonVal::as_obj) {
        if let Some(scalars) = msgs.get("ScalarCmd").and_then(JsonVal::as_arr) {
            for (fallback_idx, entry) in scalars.iter().enumerate() {
                let Some(feat) = entry.as_obj() else {
                    continue;
                };
                let index = feat
                    .get("Index")
                    .and_then(JsonVal::as_u32)
                    .unwrap_or(fallback_idx as u32);
                let actuator_type = feat
                    .get("ActuatorType")
                    .and_then(JsonVal::as_str)
                    .unwrap_or("Vibrate")
                    .to_string();
                let step_count = feat
                    .get("StepCount")
                    .and_then(JsonVal::as_u32)
                    .unwrap_or(20);
                scalar_actuators.push(ScalarActuator {
                    index,
                    actuator_type,
                    step_count,
                });
            }
        }
        if let Some(linears) = msgs.get("LinearCmd").and_then(JsonVal::as_arr) {
            for (fallback_idx, entry) in linears.iter().enumerate() {
                let index = entry
                    .as_obj()
                    .and_then(|f| f.get("Index"))
                    .and_then(JsonVal::as_u32)
                    .unwrap_or(fallback_idx as u32);
                linear_indices.push(index);
            }
        }
    }

    Some(ButtplugDevice {
        device_index,
        device_name,
        scalar_actuators,
        linear_indices,
    })
}

/// Parses a Buttplug v3 JSON array packet received over WebSocket into typed server messages.
pub fn parse_server_messages(raw_json: &str) -> Vec<ButtplugServerMessage> {
    let mut parser = JsonParser::new(raw_json);
    let Some(JsonVal::Arr(arr)) = parser.parse_val(0) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(wrapper) = item.as_obj() else {
            continue;
        };
        for (kind, payload_val) in wrapper {
            let Some(payload) = payload_val.as_obj() else {
                continue;
            };
            match kind.as_str() {
                "ServerInfo" => {
                    let server_name = payload
                        .get("ServerName")
                        .and_then(JsonVal::as_str)
                        .unwrap_or("Intiface Central")
                        .to_string();
                    let message_version = payload
                        .get("MessageVersion")
                        .and_then(JsonVal::as_u32)
                        .unwrap_or(0);
                    let max_ping_time_ms = payload
                        .get("MaxPingTime")
                        .and_then(JsonVal::as_u32)
                        .unwrap_or(0);
                    out.push(ButtplugServerMessage::ServerInfo {
                        server_name,
                        message_version,
                        max_ping_time_ms,
                    });
                }
                "Ok" => {
                    if let Some(id) = payload.get("Id").and_then(JsonVal::as_u32) {
                        out.push(ButtplugServerMessage::Ok { id });
                    }
                }
                "Error" => {
                    let id = payload.get("Id").and_then(JsonVal::as_u32).unwrap_or(0);
                    let error_message = payload
                        .get("ErrorMessage")
                        .and_then(JsonVal::as_str)
                        .unwrap_or("Unknown Buttplug error")
                        .to_string();
                    let error_code = payload
                        .get("ErrorCode")
                        .and_then(JsonVal::as_u32)
                        .unwrap_or(0);
                    out.push(ButtplugServerMessage::Error {
                        id,
                        error_message,
                        error_code,
                    });
                }
                "DeviceList" => {
                    let devices = payload
                        .get("Devices")
                        .and_then(JsonVal::as_arr)
                        .map(|list| {
                            list.iter()
                                .filter_map(JsonVal::as_obj)
                                .filter_map(parse_device_obj)
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(ButtplugServerMessage::DeviceList(devices));
                }
                "DeviceAdded" => {
                    if let Some(dev) = parse_device_obj(payload) {
                        out.push(ButtplugServerMessage::DeviceAdded(dev));
                    }
                }
                "DeviceRemoved" => {
                    if let Some(device_index) = payload.get("DeviceIndex").and_then(JsonVal::as_u32)
                    {
                        out.push(ButtplugServerMessage::DeviceRemoved { device_index });
                    }
                }
                "ScanningFinished" => {
                    out.push(ButtplugServerMessage::ScanningFinished);
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_parses_buttplug_v3_protocol_messages() {
        let req = encode_request_server_info(1, "COMPLY // VR");
        assert!(req.contains("\"RequestServerInfo\""));
        assert!(req.contains("\"MessageVersion\":3"));

        let scalar = encode_scalar_cmd(4, 2, &[(0, 0.625, "Vibrate")]);
        assert!(scalar.contains("\"ScalarCmd\""));
        assert!(scalar.contains("\"DeviceIndex\":2"));
        assert!(scalar.contains("0.6250"));

        let linear = encode_linear_cmd(5, 3, &[(0, 650, 0.85)]);
        assert!(linear.contains("\"LinearCmd\""));
        assert!(linear.contains("\"Duration\":650"));

        let stop = encode_stop_all_devices(6);
        assert_eq!(stop, r#"[{"StopAllDevices":{"Id":6}}]"#);

        let sample = r#"[
          {"ServerInfo":{"Id":1,"ServerName":"Intiface Central","MessageVersion":3,"MaxPingTime":0}},
          {"DeviceList":{"Id":2,"Devices":[
            {"DeviceName":"Lovense Lush 3","DeviceIndex":0,"DeviceMessages":{
              "ScalarCmd":[{"Index":0,"StepCount":20,"ActuatorType":"Vibrate"}],
              "StopDeviceCmd":{}
            }},
            {"DeviceName":"The Handy","DeviceIndex":1,"DeviceMessages":{
              "LinearCmd":[{"Index":0,"StepCount":100,"ActuatorType":"Position"}],
              "StopDeviceCmd":{}
            }}
          ]}}
        ]"#;
        let parsed = parse_server_messages(sample);
        assert_eq!(parsed.len(), 2);
        match &parsed[0] {
            ButtplugServerMessage::ServerInfo {
                server_name,
                message_version,
                ..
            } => {
                assert_eq!(server_name, "Intiface Central");
                assert_eq!(*message_version, 3);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match &parsed[1] {
            ButtplugServerMessage::DeviceList(devs) => {
                assert_eq!(devs.len(), 2);
                assert_eq!(devs[0].device_name, "Lovense Lush 3");
                assert_eq!(devs[0].scalar_actuators.len(), 1);
                assert_eq!(devs[0].scalar_actuators[0].actuator_type, "Vibrate");
                assert_eq!(devs[1].device_name, "The Handy");
                assert_eq!(devs[1].linear_indices, vec![0]);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
