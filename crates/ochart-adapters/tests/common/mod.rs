//! Shared local mock HTTP and WebSocket server helpers for adapter integration tests.
//!
//! Every server binds an ephemeral 127.0.0.1 port so the tests need no internet and are
//! deterministic. SHA-1 and base64 are implemented independently from ochart-net so the
//! WebSocket handshake check is not circular.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Context passed to a mock-server connection handler.
pub struct ServerHandle {
    stop: Arc<AtomicBool>,
    /// Zero-based connection index for this server.
    pub index: usize,
}

impl ServerHandle {
    /// Returns true once the test server is shutting down.
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Sleeps up to millis in small slices; returns true if stop was requested.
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
    /// Listening address.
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

    /// Ephemeral port.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Builds a scheme://127.0.0.1:port/path URL string.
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
    /// Method token.
    pub method: String,
    /// Request target including query string.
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

    /// Path component before any query string.
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("/")
    }

    /// Query string after '?' (empty when absent).
    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, query)| query)
    }
}

/// Reads one HTTP request from the stream; returns None on EOF/timeout.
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

/// Responds with a complete Content-Length HTTP response.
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

/// Starts a local HTTP server returning the scripted responses in connection order.
///
/// Each connection answers exactly one request (Connection: close) so paginated
/// fetch_history calls advance to the next scripted response.
pub fn start_http_server(
    responses: Vec<(String, Vec<u8>)>,
) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let responses = Arc::new(responses);
    let server = TestServer::start(move |mut stream, handle| {
        if let Some(request) = read_http_request(&mut stream) {
            if let Ok(mut guard) = recorded.lock() {
                guard.push(request);
            }
            if responses.is_empty() {
                return;
            }
            let index = handle.index.min(responses.len() - 1);
            let (status, body) = &responses[index];
            respond(
                &mut stream,
                status,
                &[
                    ("Content-Type", "application/json"),
                    ("Connection", "close"),
                ],
                body,
            );
        }
    });
    (server, requests)
}

/// Independent SHA-1 for computing Sec-WebSocket-Accept in the mock server.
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

/// Independent standard base64 encoder for the mock server.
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
    /// The client's Sec-WebSocket-Key.
    pub key: String,
    /// Handshake request.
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
    Some(WsHandshake { key, request })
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

/// A frame sent by the client and read by the mock server.
#[derive(Debug, Clone)]
pub struct ClientFrame {
    /// FIN bit.
    pub fin: bool,
    /// Opcode.
    pub opcode: u8,
    /// Whether the client masked the payload (must be true).
    pub masked: bool,
    /// Unmasked payload bytes.
    pub payload: Vec<u8>,
}

fn read_exact(stream: &mut TcpStream, count: usize) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; count];
    stream.read_exact(&mut buffer).ok()?;
    Some(buffer)
}

/// Reads one WebSocket frame from the client and unmasks it.
pub fn read_client_frame(stream: &mut TcpStream) -> Option<ClientFrame> {
    let header = read_exact(stream, 2)?;
    let fin = header[0] & 0x80 != 0;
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
    let payload = read_exact(stream, usize::try_from(len).ok()?)?;
    let payload = if masked {
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ mask[index % 4])
            .collect()
    } else {
        payload
    };
    Some(ClientFrame {
        fin,
        opcode,
        masked,
        payload,
    })
}

/// Recorded WebSocket handshake details for assertions.
#[derive(Debug, Default, Clone)]
pub struct WsRecord {
    /// Request target (path and query) from the upgrade request.
    pub path: String,
    /// Text frames sent by the client after the handshake.
    pub subscribe_frames: Vec<String>,
}

/// Starts a local WebSocket server that reads expected_subscribe_frames text frames and
/// then sends scripted text frames to the client.
pub fn start_ws_server(
    expected_subscribe_frames: usize,
    frames: Vec<String>,
) -> (TestServer, Arc<Mutex<WsRecord>>) {
    let record = Arc::new(Mutex::new(WsRecord::default()));
    let recorded = Arc::clone(&record);
    let server = TestServer::start(move |mut stream, handle| {
        let Some(handshake) = accept_ws_handshake(&mut stream) else {
            return;
        };
        if let Ok(mut guard) = recorded.lock() {
            guard.path = handshake.request.target.clone();
        }
        for _ in 0..expected_subscribe_frames {
            let Some(frame) = read_client_frame(&mut stream) else {
                return;
            };
            if frame.opcode == 0x1
                && let Ok(mut guard) = recorded.lock()
            {
                guard
                    .subscribe_frames
                    .push(String::from_utf8_lossy(&frame.payload).into_owned());
            }
        }
        for text in &frames {
            let encoded = server_frame(true, 0x1, text.as_bytes());
            if !write_all(&mut stream, &encoded) {
                break;
            }
        }
        let _ = stream.flush();
        handle.wait_or_stop(120);
    });
    (server, record)
}
