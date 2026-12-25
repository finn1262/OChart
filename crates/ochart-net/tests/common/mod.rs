//! Shared local mock-server helpers for ochart-net integration tests.
//!
//! Every test binds an ephemeral 127.0.0.1 port, so tests need no internet and
//! run deterministically in CI. SHA-1 and base64 are re-implemented here
//! independently from the crate under test so the WebSocket handshake check is
//! not circular.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Context passed to a mock-server connection handler.
pub struct ServerHandle {
    stop: Arc<AtomicBool>,
    /// Zero-based connection index for this server.
    pub index: usize,
}

impl ServerHandle {
    /// Returns `true` once the test server is shutting down (client test finished).
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Sleeps up to `millis` in small slices; returns `true` if stop was requested.
    pub fn wait_or_stop(&self, millis: u64) -> bool {
        let mut waited = 0u64;
        while waited < millis {
            if self.should_stop() {
                return true;
            }
            let slice = 10.min(millis - waited);
            thread::sleep(Duration::from_millis(slice));
            waited += slice;
        }
        self.should_stop()
    }
}

/// Sequential local TCP mock server bound to 127.0.0.1:0.
pub struct TestServer {
    /// Listening address (127.0.0.1:ephemeral).
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    /// Starts a server whose handler runs for each accepted connection, one at a time.
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(TcpStream, &ServerHandle) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut index = 0usize;
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(2000)));
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(2000)));
                        let handle = ServerHandle {
                            stop: Arc::clone(&stop_thread),
                            index,
                        };
                        handler(stream, &handle);
                        index += 1;
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            thread: Some(thread),
        }
    }

    /// Returns the ephemeral port.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Builds a `scheme://127.0.0.1:port/path` URL string.
    pub fn url(&self, scheme: &str, path: &str) -> String {
        format!("{scheme}://127.0.0.1:{}{path}", self.addr.port())
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Parsed HTTP request received by a mock server.
#[derive(Debug, Clone)]
pub struct TestRequest {
    /// Request line (for example `GET /path HTTP/1.1`).
    pub line: String,
    /// Method token.
    pub method: String,
    /// Request target.
    pub target: String,
    /// Headers in wire order.
    pub headers: Vec<(String, String)>,
    /// Request body (empty when no Content-Length).
    pub body: Vec<u8>,
}

impl TestRequest {
    /// Case-insensitive header lookup.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Reads one HTTP request from `stream`; returns `None` on EOF/timeout without a full request.
pub fn read_http_request(stream: &mut TcpStream) -> Option<TestRequest> {
    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) => {
                raw.push(byte[0]);
                if raw.ends_with(b"\r\n\r\n") {
                    break;
                }
                if raw.len() > 128 * 1024 {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let text = String::from_utf8(raw).ok()?;
    let mut lines = text.split("\r\n");
    let line = lines.next()?.to_owned();
    let mut parts = line.split(' ');
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    for header_line in lines {
        if header_line.is_empty() {
            break;
        }
        let (name, value) = header_line.split_once(':')?;
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    let content_length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 && stream.read_exact(&mut body).is_err() {
        return None;
    }
    Some(TestRequest {
        line,
        method,
        target,
        headers,
        body,
    })
}

/// Writes raw bytes to the stream, ignoring errors (test server side).
pub fn write_all(stream: &mut TcpStream, bytes: &[u8]) -> bool {
    stream.write_all(bytes).is_ok()
}

/// Responds with a complete Content-Length HTTP response and returns true on success.
pub fn respond(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> bool {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    if stream.write_all(head.as_bytes()).is_err() {
        return false;
    }
    stream.write_all(body).is_ok()
}

/// Independent SHA-1 for computing expected `Sec-WebSocket-Accept` values in tests.
pub fn test_sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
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
    let mut digest = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// Independent standard base64 encoder for the mock WebSocket server.
pub fn test_base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// WebSocket handshake details observed by the mock server.
pub struct WsHandshake {
    /// The client's `Sec-WebSocket-Key`.
    pub key: String,
    /// The computed `Sec-WebSocket-Accept`.
    pub accept: String,
    /// Full handshake request.
    pub request: TestRequest,
}

/// Reads a WebSocket upgrade request and writes a valid 101 response.
pub fn accept_ws_handshake(stream: &mut TcpStream) -> Option<WsHandshake> {
    let request = read_http_request(stream)?;
    let key = request.header("sec-websocket-key")?.to_owned();
    let accept = test_base64(&test_sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(response.as_bytes()).is_err() {
        return None;
    }
    Some(WsHandshake {
        key,
        accept,
        request,
    })
}

/// Reads the handshake request and replies with a caller-built raw HTTP response.
pub fn reject_ws_handshake(stream: &mut TcpStream, raw_response: &[u8]) -> bool {
    if read_http_request(stream).is_none() {
        return false;
    }
    stream.write_all(raw_response).is_ok()
}

/// Encodes an unmasked server-to-client WebSocket frame.
pub fn server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(10 + payload.len());
    frame.push(if fin { 0x80 | opcode } else { opcode });
    let len = payload.len();
    if len <= 125 {
        frame.push(len as u8);
    } else if len <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    frame
}

/// Encodes a masked client-to-server WebSocket frame (for tests of client-side parsing).
pub fn masked_server_frame(fin: bool, opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut frame = server_frame(fin, opcode, payload);
    // Rebuild with mask bit and masked payload.
    let header_len = if payload.len() <= 125 {
        2
    } else if payload.len() <= u16::MAX as usize {
        4
    } else {
        10
    };
    frame[1] |= 0x80;
    let mut out = frame[..header_len].to_vec();
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    out
}

/// A frame sent by the client and read by the mock server.
#[derive(Debug, Clone)]
pub struct ClientFrame {
    pub fin: bool,
    pub rsv: u8,
    pub opcode: u8,
    pub masked: bool,
    pub payload: Vec<u8>,
}

fn read_exact(stream: &mut TcpStream, n: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; n];
    stream.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Reads one WebSocket frame from the client and unmasks it.
pub fn read_client_frame(stream: &mut TcpStream) -> Option<ClientFrame> {
    let header = read_exact(stream, 2)?;
    let fin = header[0] & 0x80 != 0;
    let rsv = header[0] & 0x70;
    let opcode = header[0] & 0x0F;
    let masked = header[1] & 0x80 != 0;
    let len_code = header[1] & 0x7F;
    let len: u64 = match len_code {
        126 => {
            let bytes = read_exact(stream, 2)?;
            u64::from(u16::from_be_bytes([bytes[0], bytes[1]]))
        }
        127 => {
            let bytes = read_exact(stream, 8)?;
            let mut raw = [0u8; 8];
            raw.copy_from_slice(&bytes);
            u64::from_be_bytes(raw)
        }
        other => u64::from(other),
    };
    let mask = if masked {
        let bytes = read_exact(stream, 4)?;
        [bytes[0], bytes[1], bytes[2], bytes[3]]
    } else {
        [0u8; 4]
    };
    let payload = read_exact(stream, len as usize)?;
    let payload = if masked {
        payload
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect()
    } else {
        payload
    };
    Some(ClientFrame {
        fin,
        rsv,
        opcode,
        masked,
        payload,
    })
}
