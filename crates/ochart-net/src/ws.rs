//! Blocking RFC 6455 WebSocket client over plain TCP and SChannel TLS.
//!
//! Features: opening handshake validated with the client's own SHA-1 + base64
//! (`Sec-WebSocket-Accept`), client frame masking, text/binary messages,
//! fragmented message reassembly, interleaved control frames, automatic Pong
//! replies to Ping, close status-code validation, and configurable frame and
//! message size caps. Extensions (`permessage-deflate`) and subprotocols are
//! not negotiated. There is no implicit read timeout: [`WebSocket::read_message`]
//! blocks until a frame arrives, the peer closes, or the [`CancelToken`] passed
//! to [`connect_websocket`] is cancelled. Callers that must wake periodically
//! (for example to send venue keepalive text on an idle socket) use
//! [`WebSocket::read_message_timeout`], which returns `Ok(None)` when no frame
//! started within the caller's timeout.

use std::time::{Duration, Instant};

use crate::base64;
use crate::cancel::CancelToken;
use crate::error::{NetError, NetErrorKind};
use crate::header::{
    header_contains_token, header_value, validate_header_name, validate_header_value,
};
use crate::http::read_response_head;
use crate::random::fill_random;
use crate::sha1;
use crate::transport::{Conn, check_interrupt, deadline_from};
use crate::url::Url;

/// Default cap on a single WebSocket frame payload (4 MiB).
pub const DEFAULT_WS_MAX_FRAME_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
/// Default cap on a reassembled fragmented message (16 MiB).
pub const DEFAULT_WS_MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Default timeout for TCP connect, TLS handshake and WebSocket upgrade, in milliseconds.
pub const DEFAULT_WS_CONNECT_TIMEOUT_MS: u64 = 30_000;
/// Maximum payload size of a WebSocket control frame (RFC 6455 section 5.5).
pub const MAX_WS_CONTROL_PAYLOAD_BYTES: usize = 125;

/// RFC 6455 handshake GUID.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const OPCODE_CONTINUATION: u8 = 0x0;
const OPCODE_TEXT: u8 = 0x1;
const OPCODE_BINARY: u8 = 0x2;
const OPCODE_CLOSE: u8 = 0x8;
const OPCODE_PING: u8 = 0x9;
const OPCODE_PONG: u8 = 0xA;
const READ_CHUNK_BYTES: usize = 8192;

/// WebSocket client configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsConfig {
    /// Maximum accepted payload size of a single frame, in bytes.
    pub max_frame_payload_bytes: usize,
    /// Maximum accepted size of a reassembled fragmented message, in bytes.
    pub max_message_bytes: usize,
    /// Timeout for TCP connect, TLS handshake and the WebSocket upgrade (`0` = none).
    pub connect_timeout_ms: u64,
}

impl Default for WsConfig {
    fn default() -> Self {
        Self {
            max_frame_payload_bytes: DEFAULT_WS_MAX_FRAME_PAYLOAD_BYTES,
            max_message_bytes: DEFAULT_WS_MAX_MESSAGE_BYTES,
            connect_timeout_ms: DEFAULT_WS_CONNECT_TIMEOUT_MS,
        }
    }
}

impl WsConfig {
    /// Creates the default configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the per-frame payload cap in bytes.
    pub fn with_max_frame_payload_bytes(mut self, bytes: usize) -> Self {
        self.max_frame_payload_bytes = bytes;
        self
    }

    /// Sets the reassembled-message cap in bytes.
    pub fn with_max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message_bytes = bytes;
        self
    }

    /// Sets the connect/handshake timeout in milliseconds (`0` = none).
    pub fn with_connect_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.connect_timeout_ms = timeout_ms;
        self
    }

    fn validate(&self) -> Result<(), NetError> {
        if self.max_frame_payload_bytes == 0 {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                "max_frame_payload_bytes must be greater than zero",
            ));
        }
        if self.max_message_bytes == 0 {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                "max_message_bytes must be greater than zero",
            ));
        }
        Ok(())
    }
}

/// A message or control frame returned by [`WebSocket::read_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    /// Complete UTF-8 text message (fragments already reassembled).
    Text(String),
    /// Complete binary message (fragments already reassembled).
    Binary(Vec<u8>),
    /// Ping received from the peer. A matching Pong was already sent automatically.
    Ping(Vec<u8>),
    /// Unsolicited Pong received from the peer.
    Pong(Vec<u8>),
    /// Close frame received from the peer; the close frame was echoed automatically.
    Close {
        /// Close status code, when the peer supplied one.
        code: Option<u16>,
        /// UTF-8 close reason (empty when absent).
        reason: String,
    },
}

/// An open WebSocket connection.
///
/// The connection is blocking and not internally synchronized; use it from one
/// thread at a time. Every blocking read polls the [`CancelToken`] supplied to
/// [`connect_websocket`] (or [`connect_websocket_with_config`]).
pub struct WebSocket {
    conn: Conn,
    cancel: CancelToken,
    config: WsConfig,
    read_buf: Vec<u8>,
    read_pos: usize,
    fragmented_opcode: Option<u8>,
    fragment_buf: Vec<u8>,
    close_sent: bool,
    close_received: bool,
    closed: bool,
}

impl std::fmt::Debug for WebSocket {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WebSocket")
            .field("closed", &self.closed)
            .field("close_sent", &self.close_sent)
            .field("close_received", &self.close_received)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Opens a WebSocket connection with the default size caps.
///
/// `headers` are extra handshake headers (for example `Authorization` or
/// `User-Agent`); headers managed by the handshake are rejected. `timeout_ms`
/// bounds DNS, TCP connect, TLS handshake and the HTTP upgrade exchange.
///
/// # Errors
///
/// Returns [`NetError`] for invalid URLs/headers, connect/TLS/timeout/cancel
/// failures and [`NetErrorKind::Handshake`] when the server rejects or
/// mis-answers the upgrade request.
pub fn connect_websocket(
    url: &Url,
    headers: &[(String, String)],
    timeout_ms: u64,
    cancel: &CancelToken,
) -> Result<WebSocket, NetError> {
    let config = WsConfig {
        connect_timeout_ms: timeout_ms,
        ..WsConfig::default()
    };
    connect_websocket_with_config(url, headers, &config, cancel)
}

/// Opens a WebSocket connection with explicit size caps and timeout.
///
/// # Errors
///
/// Same as [`connect_websocket`] plus [`NetErrorKind::InvalidRequest`] for a
/// zero-sized configuration limit.
pub fn connect_websocket_with_config(
    url: &Url,
    headers: &[(String, String)],
    config: &WsConfig,
    cancel: &CancelToken,
) -> Result<WebSocket, NetError> {
    config.validate()?;
    if !url.is_websocket() {
        return Err(NetError::new(
            NetErrorKind::Unsupported,
            format!(
                "WebSocket client requires a ws:// or wss:// URL, got '{}'",
                url.scheme.as_str()
            ),
        ));
    }
    validate_ws_url(url)?;

    let mut extra_headers: Vec<(&str, &str)> = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        validate_header_name(name)?;
        validate_header_value(value)?;
        if is_reserved_ws_header(name) {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                format!("header '{name}' is managed by the WebSocket handshake"),
            ));
        }
        extra_headers.push((name.as_str(), value.as_str()));
    }

    let deadline = deadline_from(config.connect_timeout_ms);
    check_interrupt(deadline, cancel)?;
    let mut conn = Conn::connect(url, deadline, cancel)?;

    let mut nonce = [0u8; 16];
    fill_random(&mut nonce)?;
    let key = base64::encode(&nonce);
    let expected_accept = websocket_accept(&key);

    let mut request = Vec::with_capacity(256);
    request.extend_from_slice(b"GET ");
    request.extend_from_slice(url.path.as_bytes());
    request.extend_from_slice(b" HTTP/1.1\r\n");
    push_header(&mut request, "Host", &url.authority());
    request.extend_from_slice(b"Upgrade: websocket\r\n");
    request.extend_from_slice(b"Connection: Upgrade\r\n");
    push_header(&mut request, "Sec-WebSocket-Key", &key);
    request.extend_from_slice(b"Sec-WebSocket-Version: 13\r\n");
    request.extend_from_slice(b"User-Agent: OChart/0.0\r\n");
    for (name, value) in &extra_headers {
        push_header(&mut request, name, value);
    }
    request.extend_from_slice(b"\r\n");

    if let Err(error) = conn.write_all(&request, deadline, cancel) {
        conn.shutdown();
        return Err(error);
    }
    let mut pending = Vec::new();
    let head = match read_response_head(&mut conn, &mut pending, deadline, cancel) {
        Ok(head) => head,
        Err(error) => {
            conn.shutdown();
            return Err(map_handshake_error(error));
        }
    };
    if let Err(error) = validate_handshake_response(&head, &expected_accept) {
        conn.shutdown();
        return Err(error);
    }

    Ok(WebSocket {
        conn,
        cancel: cancel.clone(),
        config: config.clone(),
        read_buf: pending,
        read_pos: 0,
        fragmented_opcode: None,
        fragment_buf: Vec::new(),
        close_sent: false,
        close_received: false,
        closed: false,
    })
}

impl WebSocket {
    /// Returns `true` once a close frame was sent or received.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Sends a complete text message as one masked frame.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Closed`] after the connection is closed, or I/O/cancel errors.
    pub fn send_text(&mut self, text: &str) -> Result<(), NetError> {
        self.send_frame(OPCODE_TEXT, text.as_bytes(), None)
    }

    /// Sends a complete binary message as one masked frame.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Closed`] after the connection is closed, or I/O/cancel errors.
    pub fn send_binary(&mut self, data: &[u8]) -> Result<(), NetError> {
        self.send_frame(OPCODE_BINARY, data, None)
    }

    /// Sends a Ping control frame. `payload` must be at most 125 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidRequest`] for oversized payloads,
    /// [`NetErrorKind::Closed`] after close, or I/O/cancel errors.
    pub fn send_ping(&mut self, payload: &[u8]) -> Result<(), NetError> {
        self.send_control(OPCODE_PING, payload)
    }

    /// Sends a Pong control frame. `payload` must be at most 125 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidRequest`] for oversized payloads,
    /// [`NetErrorKind::Closed`] after close, or I/O/cancel errors.
    pub fn send_pong(&mut self, payload: &[u8]) -> Result<(), NetError> {
        self.send_control(OPCODE_PONG, payload)
    }

    /// Sends a Close frame with status code 1000 (normal closure) and marks the socket closed.
    ///
    /// This does not wait for the peer's Close reply; call [`WebSocket::read_message`]
    /// first if you want to observe it. The TCP connection is released on drop.
    ///
    /// # Errors
    ///
    /// Returns I/O or cancel errors from writing the close frame.
    pub fn close(&mut self) -> Result<(), NetError> {
        self.close_with(1000, "")
    }

    /// Sends a Close frame with an explicit status code and UTF-8 reason (at most 123 bytes).
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidRequest`] for invalid codes or oversized
    /// reasons, or I/O/cancel errors from writing the close frame.
    pub fn close_with(&mut self, code: u16, reason: &str) -> Result<(), NetError> {
        if !is_valid_close_code(code) {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                format!("invalid WebSocket close code {code}"),
            ));
        }
        if reason.len() > MAX_WS_CONTROL_PAYLOAD_BYTES - 2 {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                "close reason must not exceed 123 UTF-8 bytes",
            ));
        }
        if self.close_sent {
            self.closed = true;
            return Ok(());
        }
        let payload = build_close_payload(code, reason);
        self.send_frame(OPCODE_CLOSE, &payload, None)?;
        self.close_sent = true;
        self.closed = true;
        Ok(())
    }

    /// Reads the next text, binary or control message.
    ///
    /// Fragmented messages are reassembled transparently across calls; control
    /// frames interleaved between fragments are returned as [`WsMessage::Ping`],
    /// [`WsMessage::Pong`] or [`WsMessage::Close`] without losing fragment state.
    /// Pings are answered with a Pong automatically. On receiving a Close frame
    /// the peer's close is echoed (unless already sent) and the close is returned
    /// once; later calls return [`NetErrorKind::Closed`].
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Protocol`] for malformed frames, invalid UTF-8,
    /// invalid close payloads or fragmented-message violations;
    /// [`NetErrorKind::FrameTooLarge`] when a frame or reassembled message
    /// exceeds the configured cap; [`NetErrorKind::Closed`] after the close
    /// frame was consumed or the socket ended unexpectedly; timeout/cancel/I/O/TLS errors.
    pub fn read_message(&mut self) -> Result<WsMessage, NetError> {
        if self.close_received {
            return Err(NetError::new(
                NetErrorKind::Closed,
                "websocket close frame was already received",
            ));
        }
        loop {
            let frame = self.read_frame()?;
            match frame.opcode {
                OPCODE_CONTINUATION => {
                    let Some(opcode) = self.fragmented_opcode else {
                        return Err(protocol("continuation frame without a fragmented message"));
                    };
                    let new_len = self.fragment_buf.len().saturating_add(frame.payload.len());
                    if new_len > self.config.max_message_bytes {
                        return Err(message_too_large(self.config.max_message_bytes));
                    }
                    self.fragment_buf.extend_from_slice(&frame.payload);
                    if frame.fin {
                        let data = std::mem::take(&mut self.fragment_buf);
                        self.fragmented_opcode = None;
                        return finish_data_message(opcode, data);
                    }
                }
                OPCODE_TEXT | OPCODE_BINARY => {
                    if self.fragmented_opcode.is_some() {
                        return Err(protocol(
                            "new data frame received while a fragmented message is in progress",
                        ));
                    }
                    if frame.fin {
                        return finish_data_message(frame.opcode, frame.payload);
                    }
                    if frame.payload.len() > self.config.max_message_bytes {
                        return Err(message_too_large(self.config.max_message_bytes));
                    }
                    self.fragmented_opcode = Some(frame.opcode);
                    self.fragment_buf = frame.payload;
                }
                OPCODE_CLOSE => {
                    let message = parse_close_frame(&frame.payload)?;
                    if !self.close_sent {
                        let echo = match &message {
                            WsMessage::Close {
                                code: Some(code), ..
                            } => build_close_payload(*code, ""),
                            _ => Vec::new(),
                        };
                        let _ = self.send_frame(OPCODE_CLOSE, &echo, None);
                        self.close_sent = true;
                    }
                    self.closed = true;
                    self.close_received = true;
                    return Ok(message);
                }
                OPCODE_PING => {
                    if !self.close_sent && !self.closed {
                        self.send_frame(OPCODE_PONG, &frame.payload, None)?;
                    }
                    return Ok(WsMessage::Ping(frame.payload));
                }
                OPCODE_PONG => return Ok(WsMessage::Pong(frame.payload)),
                other => {
                    return Err(protocol(format!("unexpected WebSocket opcode 0x{other:X}")));
                }
            }
        }
    }

    /// Reads the next message, returning `Ok(None)` when no frame started within `timeout`.
    ///
    /// This is a thin waiting wrapper around [`WebSocket::read_message`] for callers that must
    /// wake periodically (for example to send venue keepalive text on an idle socket). While the
    /// connection is idle it waits up to `timeout` for the first byte of the next frame; a
    /// zero timeout polls without blocking. Once the first byte of a frame has arrived, the
    /// remainder of that frame (and any continuation frames) is read exactly like
    /// [`WebSocket::read_message`], so a timeout never tears or corrupts a partially received
    /// frame. A timeout is reported only as `Ok(None)`; cancellation with the token passed to
    /// [`connect_websocket`] and every protocol/I/O error are returned as `Err`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`WebSocket::read_message`], except that an idle expiry of
    /// `timeout` is `Ok(None)` instead of [`NetErrorKind::Timeout`](crate::NetErrorKind::Timeout).
    pub fn read_message_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<WsMessage>, NetError> {
        if self.close_received {
            return Err(NetError::new(
                NetErrorKind::Closed,
                "websocket close frame was already received",
            ));
        }
        if self.buffered_len() == 0 {
            let deadline = Instant::now().checked_add(timeout);
            if !self.wait_for_first_byte(deadline)? {
                return Ok(None);
            }
        }
        self.read_message().map(Some)
    }

    /// Bytes already buffered for the next frame.
    fn buffered_len(&self) -> usize {
        self.read_buf.len().saturating_sub(self.read_pos)
    }

    /// Waits until at least one byte is buffered or `deadline` passes.
    ///
    /// Returns `Ok(true)` once data is buffered, `Ok(false)` when the deadline expired with no
    /// bytes received, and an error on close, cancellation, I/O failure or protocol-independent
    /// TLS failure.
    fn wait_for_first_byte(&mut self, deadline: Option<Instant>) -> Result<bool, NetError> {
        if self.buffered_len() > 0 {
            return Ok(true);
        }
        if self.read_pos > 0 {
            self.read_buf.drain(..self.read_pos);
            self.read_pos = 0;
        }
        let mut chunk = [0u8; READ_CHUNK_BYTES];
        match self.conn.read(&mut chunk, deadline, &self.cancel) {
            Ok(0) => Err(NetError::new(
                NetErrorKind::Closed,
                "websocket connection closed unexpectedly",
            )),
            Ok(count) => {
                self.read_buf.extend_from_slice(&chunk[..count]);
                Ok(true)
            }
            Err(error) if error.kind() == NetErrorKind::Timeout => {
                if deadline.is_none() {
                    return Err(error);
                }
                if self.cancel.is_cancelled() {
                    return Err(NetError::cancelled());
                }
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn send_control(&mut self, opcode: u8, payload: &[u8]) -> Result<(), NetError> {
        if payload.len() > MAX_WS_CONTROL_PAYLOAD_BYTES {
            return Err(NetError::new(
                NetErrorKind::InvalidRequest,
                format!(
                    "control frame payload of {} bytes exceeds the {MAX_WS_CONTROL_PAYLOAD_BYTES} byte limit",
                    payload.len()
                ),
            ));
        }
        self.send_frame(opcode, payload, None)
    }

    fn send_frame(
        &mut self,
        opcode: u8,
        payload: &[u8],
        deadline: Option<Instant>,
    ) -> Result<(), NetError> {
        if self.closed || self.close_sent {
            return Err(NetError::new(NetErrorKind::Closed, "websocket is closed"));
        }
        let length = payload.len();
        let mut frame = Vec::with_capacity(14 + length);
        frame.push(0x80 | opcode);
        if length <= 125 {
            frame.push(0x80 | (length as u8));
        } else if length <= usize::from(u16::MAX) {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
        let mut mask = [0u8; 4];
        fill_random(&mut mask)?;
        frame.extend_from_slice(&mask);
        let start = frame.len();
        frame.resize(start + length, 0);
        for (index, byte) in payload.iter().enumerate() {
            frame[start + index] = byte ^ mask[index % 4];
        }
        self.conn.write_all(&frame, deadline, &self.cancel)
    }

    fn ensure_buffered(&mut self, needed: usize) -> Result<(), NetError> {
        loop {
            if self.read_buf.len() - self.read_pos >= needed {
                return Ok(());
            }
            if self.read_pos > 0 {
                self.read_buf.drain(..self.read_pos);
                self.read_pos = 0;
            }
            let mut chunk = [0u8; READ_CHUNK_BYTES];
            let count = self.conn.read(&mut chunk, None, &self.cancel)?;
            if count == 0 {
                return Err(NetError::new(
                    NetErrorKind::Closed,
                    "websocket connection closed unexpectedly",
                ));
            }
            self.read_buf.extend_from_slice(&chunk[..count]);
        }
    }

    fn take_bytes(&mut self, length: usize) -> Result<Vec<u8>, NetError> {
        self.ensure_buffered(length)?;
        let end = self.read_pos + length;
        let bytes = self.read_buf[self.read_pos..end].to_vec();
        self.read_pos = end;
        if self.read_pos >= self.read_buf.len() {
            self.read_buf.clear();
            self.read_pos = 0;
        }
        Ok(bytes)
    }

    fn read_frame(&mut self) -> Result<RawFrame, NetError> {
        let header = self.take_bytes(2)?;
        let first = header[0];
        let second = header[1];
        let fin = first & 0x80 != 0;
        let reserved = first & 0x70;
        let opcode = first & 0x0F;
        let masked = second & 0x80 != 0;
        let length_code = second & 0x7F;
        if reserved != 0 {
            return Err(protocol(
                "server frame sets reserved bits without a negotiated extension",
            ));
        }
        if masked {
            return Err(protocol(
                "server sent a masked frame (RFC 6455 requires unmasked server frames)",
            ));
        }
        if !matches!(
            opcode,
            OPCODE_CONTINUATION
                | OPCODE_TEXT
                | OPCODE_BINARY
                | OPCODE_CLOSE
                | OPCODE_PING
                | OPCODE_PONG
        ) {
            return Err(protocol(format!("unknown WebSocket opcode 0x{opcode:X}")));
        }
        let payload_length: u64 = match length_code {
            126 => {
                let bytes = self.take_bytes(2)?;
                u64::from(u16::from_be_bytes([bytes[0], bytes[1]]))
            }
            127 => {
                let bytes = self.take_bytes(8)?;
                let mut raw = [0u8; 8];
                raw.copy_from_slice(&bytes);
                let value = u64::from_be_bytes(raw);
                if value & (1u64 << 63) != 0 {
                    return Err(protocol(
                        "server frame uses a 64-bit length with the most significant bit set",
                    ));
                }
                value
            }
            other => u64::from(other),
        };
        let is_control = opcode & 0x08 != 0;
        if is_control {
            if !fin {
                return Err(protocol("control frames must not be fragmented"));
            }
            if payload_length > MAX_WS_CONTROL_PAYLOAD_BYTES as u64 {
                return Err(protocol("control frame payload exceeds 125 bytes"));
            }
        } else if payload_length > self.config.max_frame_payload_bytes as u64 {
            return Err(frame_too_large(self.config.max_frame_payload_bytes));
        }
        let payload = if payload_length == 0 {
            Vec::new()
        } else {
            let length = usize::try_from(payload_length)
                .map_err(|_| frame_too_large(self.config.max_frame_payload_bytes))?;
            self.take_bytes(length)?
        };
        Ok(RawFrame {
            fin,
            opcode,
            payload,
        })
    }
}

struct RawFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

fn finish_data_message(opcode: u8, data: Vec<u8>) -> Result<WsMessage, NetError> {
    if opcode == OPCODE_TEXT {
        String::from_utf8(data)
            .map(WsMessage::Text)
            .map_err(|_| protocol("text message is not valid UTF-8"))
    } else {
        Ok(WsMessage::Binary(data))
    }
}

fn parse_close_frame(payload: &[u8]) -> Result<WsMessage, NetError> {
    if payload.is_empty() {
        return Ok(WsMessage::Close {
            code: None,
            reason: String::new(),
        });
    }
    if payload.len() == 1 {
        return Err(protocol(
            "close frame payload must be empty or at least 2 bytes",
        ));
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    if !is_valid_close_code(code) {
        return Err(protocol(format!("invalid close status code {code}")));
    }
    let reason = String::from_utf8(payload[2..].to_vec())
        .map_err(|_| protocol("close reason is not valid UTF-8"))?;
    Ok(WsMessage::Close {
        code: Some(code),
        reason,
    })
}

fn is_valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

fn build_close_payload(code: u16, reason: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(2 + reason.len());
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(reason.as_bytes());
    payload
}

/// Computes the `Sec-WebSocket-Accept` value for a client key.
pub(crate) fn websocket_accept(key: &str) -> String {
    let mut data = Vec::with_capacity(key.len() + WS_GUID.len());
    data.extend_from_slice(key.as_bytes());
    data.extend_from_slice(WS_GUID.as_bytes());
    base64::encode(&sha1::sha1(&data))
}

fn validate_handshake_response(
    head: &crate::http::ResponseHead,
    expected_accept: &str,
) -> Result<(), NetError> {
    if head.status != 101 {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            format!(
                "server rejected WebSocket upgrade with HTTP status {}",
                head.status
            ),
        ));
    }
    if head.minor_version != 1 {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            "WebSocket upgrade response must be HTTP/1.1",
        ));
    }
    if !header_contains_token(&head.headers, "upgrade", "websocket") {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            "WebSocket upgrade response is missing 'Upgrade: websocket'",
        ));
    }
    if !header_contains_token(&head.headers, "connection", "upgrade") {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            "WebSocket upgrade response is missing 'Connection: Upgrade'",
        ));
    }
    match header_value(&head.headers, "sec-websocket-accept") {
        Some(value) if value == expected_accept => {}
        _ => {
            return Err(NetError::new(
                NetErrorKind::Handshake,
                "WebSocket upgrade response has a missing or invalid Sec-WebSocket-Accept",
            ));
        }
    }
    if header_value(&head.headers, "sec-websocket-extensions").is_some() {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            "server negotiated a WebSocket extension that was not requested",
        ));
    }
    if header_value(&head.headers, "sec-websocket-protocol").is_some() {
        return Err(NetError::new(
            NetErrorKind::Handshake,
            "server selected a WebSocket subprotocol that was not requested",
        ));
    }
    Ok(())
}

fn map_handshake_error(error: NetError) -> NetError {
    if error.kind() == NetErrorKind::Protocol {
        NetError::new(NetErrorKind::Handshake, error.message().to_owned())
    } else {
        error
    }
}

fn validate_ws_url(url: &Url) -> Result<(), NetError> {
    if url.host.is_empty()
        || !url
            .host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b':'))
    {
        return Err(NetError::new(
            NetErrorKind::InvalidUrl,
            "URL host is empty or contains invalid characters",
        ));
    }
    if !url.path.starts_with('/')
        || url
            .path
            .bytes()
            .any(|byte| byte <= 0x20 || byte == 0x7F || byte == b'#')
    {
        return Err(NetError::new(
            NetErrorKind::InvalidUrl,
            "URL path must start with '/' and contain no whitespace, control characters or fragments",
        ));
    }
    Ok(())
}

fn is_reserved_ws_header(name: &str) -> bool {
    [
        "host",
        "upgrade",
        "connection",
        "sec-websocket-key",
        "sec-websocket-version",
        "sec-websocket-extensions",
        "sec-websocket-protocol",
    ]
    .iter()
    .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

fn push_header(output: &mut Vec<u8>, name: &str, value: &str) {
    output.extend_from_slice(name.as_bytes());
    output.extend_from_slice(b": ");
    output.extend_from_slice(value.as_bytes());
    output.extend_from_slice(b"\r\n");
}

fn protocol(message: impl Into<String>) -> NetError {
    NetError::new(NetErrorKind::Protocol, message)
}

fn frame_too_large(limit: usize) -> NetError {
    NetError::new(
        NetErrorKind::FrameTooLarge,
        format!("WebSocket frame exceeds the configured limit of {limit} bytes"),
    )
}

fn message_too_large(limit: usize) -> NetError {
    NetError::new(
        NetErrorKind::FrameTooLarge,
        format!("WebSocket message exceeds the configured limit of {limit} bytes"),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        WS_GUID, WsConfig, WsMessage, build_close_payload, is_valid_close_code, parse_close_frame,
        websocket_accept,
    };
    use crate::base64;
    use crate::sha1::sha1;

    #[test]
    fn rfc_6455_accept_key_example() {
        assert_eq!(
            websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        let expected = base64::encode(&sha1(
            format!("dGhlIHNhbXBsZSBub25jZQ=={WS_GUID}").as_bytes(),
        ));
        assert_eq!(expected, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn validates_close_codes_and_payloads() {
        for valid in [
            1000u16, 1001, 1002, 1003, 1007, 1008, 1009, 1010, 1011, 1012, 1013, 1014, 3000, 4999,
        ] {
            assert!(is_valid_close_code(valid), "{valid}");
        }
        for invalid in [0u16, 999, 1004, 1005, 1006, 1015, 1016, 2999, 5000, 65535] {
            assert!(!is_valid_close_code(invalid), "{invalid}");
        }
        assert_eq!(
            parse_close_frame(&[]).expect("empty close"),
            WsMessage::Close {
                code: None,
                reason: String::new()
            }
        );
        assert_eq!(
            parse_close_frame(&build_close_payload(1000, "bye")).expect("close"),
            WsMessage::Close {
                code: Some(1000),
                reason: "bye".to_owned()
            }
        );
        assert_eq!(
            parse_close_frame(&[0x03]).expect_err("1 byte").kind(),
            crate::NetErrorKind::Protocol
        );
        assert_eq!(
            parse_close_frame(&[0x03, 0xED])
                .expect_err("1005 reserved")
                .kind(),
            crate::NetErrorKind::Protocol
        );
        let mut bad_utf8 = 1000u16.to_be_bytes().to_vec();
        bad_utf8.push(0xFF);
        assert_eq!(
            parse_close_frame(&bad_utf8).expect_err("bad utf8").kind(),
            crate::NetErrorKind::Protocol
        );
    }

    #[test]
    fn config_validation() {
        assert!(WsConfig::new().validate().is_ok());
        assert!(
            WsConfig::new()
                .with_max_frame_payload_bytes(0)
                .validate()
                .is_err()
        );
        assert!(
            WsConfig::new()
                .with_max_message_bytes(0)
                .validate()
                .is_err()
        );
    }
}
