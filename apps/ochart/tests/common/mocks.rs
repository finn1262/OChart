//! Local mock HTTP/WebSocket servers and recording notifier used by the Phase B2 tests.
//! Everything binds to 127.0.0.1:0 and is deterministic; no real venue is contacted.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ochart::alerts_ui::AlertNotifier;

/// One request received by the mock webhook server.
#[derive(Clone, Debug)]
pub struct RecordedHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RecordedHttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Minimal HTTP/1.1 server for webhook tests: records requests and answers with the configured
/// sequence of status codes (the last entry repeats).
pub struct WebhookServer {
    pub url: String,
    pub requests: Arc<Mutex<Vec<RecordedHttpRequest>>>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    handle: Option<JoinHandle<()>>,
}

impl WebhookServer {
    pub fn start(statuses: &[u16]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind webhook mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let statuses: Vec<u16> = if statuses.is_empty() {
            vec![200]
        } else {
            statuses.to_vec()
        };
        let reqs = Arc::clone(&requests);
        let stop_flag = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name(String::from("mock-webhook"))
            .spawn(move || {
                let mut index = 0usize;
                while !stop_flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
                            if let Some(request) = read_http_request(&mut stream) {
                                let status = statuses[index.min(statuses.len() - 1)];
                                index += 1;
                                reqs.lock().expect("lock").push(request);
                                let response = format!(
                                    "HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                                );
                                let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
                                let _ = stream.write_all(response.as_bytes());
                                let _ = stream.flush();
                                let _ = stream.shutdown(std::net::Shutdown::Both);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(3));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn mock webhook");
        Self {
            url: format!("http://{addr}/hook"),
            requests,
            stop,
            addr,
            handle: Some(handle),
        }
    }

    pub fn count(&self) -> usize {
        self.requests.lock().expect("lock").len()
    }

    pub fn snapshot(&self) -> Vec<RecordedHttpRequest> {
        self.requests.lock().expect("lock").clone()
    }
}

impl Drop for WebhookServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<RecordedHttpRequest> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end;
    loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_subslice(&buffer, b"\r\n\r\n") {
            header_end = position + 4;
            break;
        }
        if buffer.len() > 128 * 1024 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buffer[..header_end - 4]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_owned();
            let value = value.trim().to_owned();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = value.parse().unwrap_or(0);
            }
            headers.push((key, value));
        }
    }
    let mut body = buffer[header_end..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    Some(RecordedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

/// Mock history REST server for Binance-shaped kline arrays (any path is answered with the
/// configured body).
pub struct MockHistoryServer {
    pub base_url: String,
    pub body: String,
    pub requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    handle: Option<JoinHandle<()>>,
}

impl MockHistoryServer {
    pub fn start(rows: &[(i64, f64, f64, f64, f64, f64)]) -> Self {
        let body = binance_kline_history(rows);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind history mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let stop_flag = Arc::clone(&stop);
        let count = Arc::clone(&requests);
        let payload = body.clone();
        let handle = thread::Builder::new()
            .name(String::from("mock-history"))
            .spawn(move || {
                while !stop_flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Accepted sockets must be switched to blocking mode explicitly so a
                            // partially written response can never be dropped on a loaded runner.
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
                            let mut scratch = [0u8; 2048];
                            let mut seen = 0usize;
                            while seen < scratch.len() {
                                match stream.read(&mut scratch[seen..]) {
                                    Ok(0) => break,
                                    Ok(read) => {
                                        seen += read;
                                        if find_subslice(&scratch[..seen], b"\r\n\r\n").is_some() {
                                            break;
                                        }
                                    }
                                    Err(error)
                                        if error.kind() == std::io::ErrorKind::Interrupted =>
                                    {
                                        continue;
                                    }
                                    Err(_) => break,
                                }
                            }
                            count.fetch_add(1, Ordering::SeqCst);
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = stream.write_all(response.as_bytes());
                            let _ = stream.flush();
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(3));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn mock history");
        Self {
            base_url: format!("http://{addr}"),
            body,
            requests,
            stop,
            addr,
            handle: Some(handle),
        }
    }

    pub fn count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for MockHistoryServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// One scripted action of a mock WebSocket connection.
#[derive(Clone, Debug)]
pub enum WsStep {
    Text(String),
    Sleep(u64),
    CloseAbrupt,
    CloseFrame,
    /// Close the TCP connection before completing the WebSocket handshake, so the client's
    /// connect attempt fails (used to simulate a venue outage that exhausts reconnects).
    RejectHandshake,
}

/// Mock WebSocket server: each accepted connection runs the next script (the last script
/// repeats). Performs a real RFC 6455 handshake with a valid Sec-WebSocket-Accept header.
pub struct MockWsServer {
    pub url: String,
    pub connections: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    handle: Option<JoinHandle<()>>,
}

impl MockWsServer {
    /// Each accepted connection runs the next script; the last script repeats afterwards.
    pub fn start(scripts: Vec<Vec<WsStep>>) -> Self {
        Self::start_inner(scripts, None)
    }

    /// Each accepted connection runs the next script; once the scripts are exhausted every
    /// further connection (for example after a feed Retry) runs `fallback`.
    pub fn start_with_fallback(scripts: Vec<Vec<WsStep>>, fallback: Vec<WsStep>) -> Self {
        Self::start_inner(scripts, Some(fallback))
    }

    fn start_inner(scripts: Vec<Vec<WsStep>>, fallback: Option<Vec<WsStep>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ws mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let stop_flag = Arc::clone(&stop);
        let conns = Arc::clone(&connections);
        let handle = thread::Builder::new()
            .name(String::from("mock-ws"))
            .spawn(move || {
                let mut queue: VecDeque<Vec<WsStep>> = scripts.into_iter().collect();
                let mut last_script: Vec<WsStep> = Vec::new();
                while !stop_flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                            conns.fetch_add(1, Ordering::SeqCst);
                            let script = match queue.pop_front() {
                                Some(script) => {
                                    last_script = script.clone();
                                    script
                                }
                                None => fallback.clone().unwrap_or_else(|| last_script.clone()),
                            };
                            let _ = thread::Builder::new()
                                .name(String::from("mock-ws-conn"))
                                .spawn(move || {
                                    if matches!(script.first(), Some(WsStep::RejectHandshake)) {
                                        let _ = stream.shutdown(std::net::Shutdown::Both);
                                        return;
                                    }
                                    if !handshake_ws(&mut stream) {
                                        return;
                                    }
                                    for step in script {
                                        match step {
                                            WsStep::RejectHandshake => break,
                                            WsStep::Text(text) => {
                                                if send_text_frame(&mut stream, &text).is_err() {
                                                    break;
                                                }
                                            }
                                            WsStep::Sleep(ms) => {
                                                thread::sleep(Duration::from_millis(ms))
                                            }
                                            WsStep::CloseAbrupt => break,
                                            WsStep::CloseFrame => {
                                                let _ = stream.write_all(&[0x88, 0x02, 0x03, 0xE8]);
                                                let _ = stream.flush();
                                                break;
                                            }
                                        }
                                    }
                                    let _ = stream.shutdown(std::net::Shutdown::Both);
                                });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(3));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn mock ws");
        Self {
            url: format!("ws://{addr}"),
            connections,
            stop,
            addr,
            handle: Some(handle),
        }
    }

    pub fn connection_count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

impl Drop for MockWsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handshake_ws(stream: &mut TcpStream) -> bool {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let Ok(read) = stream.read(&mut chunk) else {
            return false;
        };
        if read == 0 {
            return false;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if find_subslice(&buffer, b"\r\n\r\n").is_some() {
            break;
        }
        if buffer.len() > 64 * 1024 {
            return false;
        }
    }
    let head = String::from_utf8_lossy(&buffer).into_owned();
    let mut key = String::new();
    for line in head.split("\r\n") {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("sec-websocket-key")
        {
            key = value.trim().to_owned();
        }
    }
    if key.is_empty() {
        return false;
    }
    let accept = base64_encode(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(response.as_bytes()).is_ok() && stream.flush().is_ok()
}

fn send_text_frame(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    let payload = text.as_bytes();
    let mut frame = vec![0x81u8];
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

pub fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len())
        .find(|&index| &haystack[index..index + needle.len()] == needle)
}

/// Binance-shaped REST kline array: `[[openTime, open, high, low, close, volume], ...]`.
pub fn binance_kline_history(rows: &[(i64, f64, f64, f64, f64, f64)]) -> String {
    let mut out = String::from("[");
    for (index, (time, open, high, low, close, volume)) in rows.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "[{time},\"{open}\",\"{high}\",\"{low}\",\"{close}\",\"{volume}\",{},\"0\",0,\"0\",\"0\",\"0\"]",
            time + 59_999
        ));
    }
    out.push(']');
    out
}

/// Binance-shaped WebSocket kline event.
#[allow(clippy::too_many_arguments)]
pub fn binance_ws_kline(
    symbol: &str,
    interval: &str,
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    closed: bool,
) -> String {
    format!(
        "{{\"e\":\"kline\",\"E\":{},\"s\":\"{symbol}\",\"k\":{{\"t\":{time},\"T\":{},\"s\":\"{symbol}\",\"i\":\"{interval}\",\"o\":\"{open}\",\"c\":\"{close}\",\"h\":\"{high}\",\"l\":\"{low}\",\"v\":\"{volume}\",\"x\":{closed}}}}}",
        time + 59_999,
        time + 59_999
    )
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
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
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Recording alert notifier for tests (never touches the OS notification APIs).
#[derive(Clone, Default)]
pub struct RecordingNotifier {
    pub log: Arc<Mutex<NotifierLog>>,
}

#[derive(Default, Debug)]
pub struct NotifierLog {
    pub notifications: Vec<(String, String)>,
    pub beeps: usize,
}

impl RecordingNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn notifications(&self) -> Vec<(String, String)> {
        self.log.lock().expect("lock").notifications.clone()
    }

    pub fn beep_count(&self) -> usize {
        self.log.lock().expect("lock").beeps
    }
}

impl AlertNotifier for RecordingNotifier {
    fn notify(&mut self, title: &str, body: &str) {
        self.log
            .lock()
            .expect("lock")
            .notifications
            .push((title.to_owned(), body.to_owned()));
    }

    fn beep(&mut self) {
        self.log.lock().expect("lock").beeps += 1;
    }
}
