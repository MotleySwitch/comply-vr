use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WS_MAGIC_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const MAX_WS_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

/// Minimal pure-Rust RFC 6455 WebSocket client over `TcpStream` (zero external dependencies).
///
/// Designed specifically for local Intiface Central (`ws://127.0.0.1:12345`) Buttplug v3 sessions.
pub struct WsClient {
    stream: TcpStream,
    mask_state: u64,
    read_buf: Vec<u8>,
    frag_buf: Vec<u8>,
    frag_active: bool,
}

impl WsClient {
    /// Connects to `host:port` with `path` and completes the RFC 6455 HTTP/1.1 WebSocket Upgrade.
    pub fn connect(
        host: &str,
        port: u16,
        path: &str,
        connect_timeout: Duration,
    ) -> io::Result<Self> {
        let host_authority = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let addrs: Vec<_> = host_authority.to_socket_addrs()?.collect();
        if addrs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "could not resolve host",
            ));
        }
        let mut last_err = None;
        let mut connected = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, connect_timeout) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut stream = connected.ok_or_else(|| {
            last_err.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    "could not connect to host",
                )
            })
        })?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;

        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        let mut mask_state = seed ^ 0xA5A5_5A5A_1234_5678;

        let mut nonce = [0u8; 16];
        for chunk in nonce.chunks_exact_mut(4) {
            mask_state = xorshift64(mask_state);
            chunk.copy_from_slice(&(mask_state as u32).to_le_bytes());
        }
        let client_key = base64_encode(&nonce);
        let expected_accept = compute_ws_accept_key(&client_key);

        let clean_path = if path.is_empty() { "/" } else { path };
        let req = format!(
            "GET {clean_path} HTTP/1.1\r\n\
             Host: {host_authority}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {client_key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes())?;
        stream.flush()?;

        // Read HTTP response header until `\r\n\r\n`.
        let mut header_bytes = Vec::with_capacity(512);
        let mut tmp = [0u8; 256];
        let header_end = loop {
            let n = stream.read(&mut tmp)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "EOF during WebSocket handshake",
                ));
            }
            header_bytes.extend_from_slice(&tmp[..n]);
            if let Some(pos) = find_header_end(&header_bytes) {
                break pos;
            }
            if header_bytes.len() > 8192 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WebSocket handshake header exceeded 8 KiB",
                ));
            }
        };

        let header_str = std::str::from_utf8(&header_bytes[..header_end]).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 handshake response")
        })?;
        let mut lines = header_str.lines();
        let status = lines.next().unwrap_or_default();
        if !status.contains("101") {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("WebSocket upgrade rejected: {status}"),
            ));
        }
        let accept_ok = lines.any(|line| {
            let Some((k, v)) = line.split_once(':') else {
                return false;
            };
            k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == expected_accept
        });
        if !accept_ok {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Sec-WebSocket-Accept header",
            ));
        }

        // Preserve any trailing bytes sent immediately after the HTTP header.
        let leftover = header_bytes[header_end + 4..].to_vec();
        // Switch socket to short poll timeout so worker loop stays responsive for emergency stops.
        stream.set_read_timeout(Some(Duration::from_millis(20)))?;
        stream.set_write_timeout(Some(Duration::from_millis(500)))?;

        Ok(Self {
            stream,
            mask_state,
            read_buf: leftover,
            frag_buf: Vec::new(),
            frag_active: false,
        })
    }

    /// Sends a masked RFC 6455 text frame to the server.
    pub fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.send_frame(0x1, text.as_bytes())
    }

    /// Sends a masked RFC 6455 Close frame (best-effort).
    pub fn send_close(&mut self) -> io::Result<()> {
        self.send_frame(0x8, &[])
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        self.mask_state = xorshift64(self.mask_state);
        let mask = (self.mask_state as u32).to_le_bytes();

        let len = payload.len();
        let mut frame = Vec::with_capacity(len + 14);
        frame.push(0x80 | (opcode & 0x0F)); // FIN = 1
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }

        self.stream.write_all(&frame)?;
        self.stream.flush()
    }

    /// Attempts to receive the next complete UTF-8 text message (returns `Ok(None)` on read timeout).
    /// Fragmented messages are buffered across calls so stalled fragments never block `EmergencyStopAll`.
    /// Automatically answers Ping frames with Pong and surfaces Close frames as `UnexpectedEof`.
    pub fn try_recv_text(&mut self) -> io::Result<Option<String>> {
        loop {
            let Some((fin, opcode, payload)) = self.try_read_frame()? else {
                return Ok(None);
            };

            match opcode {
                0x1 => {
                    // Text frame
                    if fin && !self.frag_active {
                        let s = String::from_utf8(payload).map_err(|_| {
                            io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 WS text")
                        })?;
                        return Ok(Some(s));
                    }
                    self.frag_buf.clear();
                    self.frag_buf.extend_from_slice(&payload);
                    self.frag_active = true;
                    if fin {
                        self.frag_active = false;
                        let completed = std::mem::take(&mut self.frag_buf);
                        let s = String::from_utf8(completed).map_err(|_| {
                            io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 WS text")
                        })?;
                        return Ok(Some(s));
                    }
                }
                0x0 => {
                    // Continuation frame
                    if !self.frag_active {
                        continue;
                    }
                    if self.frag_buf.len().saturating_add(payload.len()) > MAX_WS_MESSAGE_BYTES {
                        self.frag_buf.clear();
                        self.frag_active = false;
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "WebSocket fragmented message exceeded 2 MiB safety limit",
                        ));
                    }
                    self.frag_buf.extend_from_slice(&payload);
                    if fin {
                        self.frag_active = false;
                        let completed = std::mem::take(&mut self.frag_buf);
                        let s = String::from_utf8(completed).map_err(|_| {
                            io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 WS text")
                        })?;
                        return Ok(Some(s));
                    }
                }
                0x9 => {
                    // Ping -> reply with Pong carrying identical payload.
                    let _ = self.send_frame(0xA, &payload);
                }
                0xA => {
                    // Pong -> ignore.
                }
                0x8 => {
                    // Close frame
                    let _ = self.send_close();
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "WebSocket closed by server",
                    ));
                }
                _ => {}
            }
        }
    }

    fn try_read_frame(&mut self) -> io::Result<Option<(bool, u8, Vec<u8>)>> {
        // Fill buffer if we don't yet have a 2-byte header.
        if self.read_buf.len() < 2 && !self.fill_some()? {
            return Ok(None);
        }
        while self.read_buf.len() < 2 {
            if !self.fill_some()? {
                return Ok(None);
            }
        }

        let b0 = self.read_buf[0];
        let b1 = self.read_buf[1];
        let fin = (b0 & 0x80) != 0;
        let opcode = b0 & 0x0F;
        let masked = (b1 & 0x80) != 0;
        let len_code = (b1 & 0x7F) as usize;

        let mut header_len = 2usize;
        let payload_len = if len_code < 126 {
            len_code
        } else if len_code == 126 {
            header_len += 2;
            while self.read_buf.len() < header_len {
                if !self.fill_some()? {
                    return Ok(None);
                }
            }
            u16::from_be_bytes([self.read_buf[2], self.read_buf[3]]) as usize
        } else {
            header_len += 8;
            while self.read_buf.len() < header_len {
                if !self.fill_some()? {
                    return Ok(None);
                }
            }
            u64::from_be_bytes([
                self.read_buf[2],
                self.read_buf[3],
                self.read_buf[4],
                self.read_buf[5],
                self.read_buf[6],
                self.read_buf[7],
                self.read_buf[8],
                self.read_buf[9],
            ]) as usize
        };

        if payload_len > 2 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket frame exceeded 2 MiB safety limit",
            ));
        }

        let mask_offset = header_len;
        if masked {
            header_len += 4;
        }
        let total_len = header_len + payload_len;
        while self.read_buf.len() < total_len {
            if !self.fill_some()? {
                return Ok(None);
            }
        }

        let mut payload = self.read_buf[header_len..total_len].to_vec();
        if masked {
            let mask = &self.read_buf[mask_offset..mask_offset + 4];
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        self.read_buf.drain(..total_len);
        Ok(Some((fin, opcode, payload)))
    }

    fn fill_some(&mut self) -> io::Result<bool> {
        let mut tmp = [0u8; 2048];
        match self.stream.read(&mut tmp) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "WebSocket peer disconnected",
            )),
            Ok(n) => {
                self.read_buf.extend_from_slice(&tmp[..n]);
                Ok(true)
            }
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
}

/// Computes the RFC 6455 `Sec-WebSocket-Accept` value `Base64(SHA1(key + GUID))`.
pub fn compute_ws_accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_MAGIC_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_MAGIC_GUID.as_bytes());
    let digest = sha1(&input);
    base64_encode(&digest)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

#[inline]
fn xorshift64(mut x: u64) -> u64 {
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

/// Minimal RFC 3174 SHA-1 used strictly for the RFC 6455 WebSocket handshake accept header.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in padded.chunks_exact(64) {
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_websocket_accept_key_matches_spec_vector() {
        // Canonical RFC 6455 Section 1.3 test vector.
        let accept = compute_ws_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }
}
