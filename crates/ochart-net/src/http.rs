//! Blocking HTTP/1.1 client over plain TCP and SChannel TLS.
//!
//! Supports `GET` and `POST`, keep-alive connection reuse, `Content-Length`,
//! `Transfer-Encoding: chunked`, close-delimited bodies, bounded redirects,
//! total request deadlines, cooperative cancellation and response size caps.
//! HTTP/2, compression codings, proxies and `Expect: 100-continue` are not
//! implemented. Non-2xx responses are returned as [`HttpResponse`] values, not errors.

use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::cancel::CancelToken;
use crate::error::{NetError, NetErrorKind};
use crate::header::{
    header_contains_token, header_value, validate_header_name, validate_header_value,
};
use crate::transport::{Conn, check_interrupt, deadline_from};
use crate::url::{Url, UrlScheme};

/// Default total timeout for a single [`HttpClient::send`] call including redirects, in milliseconds.
pub const DEFAULT_HTTP_TIMEOUT_MS: u64 = 30_000;
/// Default maximum number of redirects followed by [`HttpClient::send`].
pub const DEFAULT_MAX_REDIRECTS: u8 = 5;
/// Default maximum response body size in bytes (16 MiB).
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_CHUNK_LINE_BYTES: usize = 4096;
const MAX_TRAILER_BYTES: usize = 8 * 1024;
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const POOL_MAX_IDLE: usize = 8;

/// HTTP request method supported by [`HttpClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    /// `GET`
    Get,
    /// `POST`
    Post,
}

impl HttpMethod {
    /// Returns the upper-case method token.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A single HTTP request description.
///
/// Build with [`HttpRequest::get`] or [`HttpRequest::post`] and the `with_*`
/// builder methods. The URL is validated when [`HttpClient::send`] runs, so
/// builders stay infallible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    method: HttpMethod,
    url: Url,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    timeout_ms: u64,
    max_redirects: u8,
    max_response_bytes: usize,
}

impl HttpRequest {
    /// Creates a `GET` request with default timeout, redirect and size limits.
    pub fn get(url: Url) -> Self {
        Self {
            method: HttpMethod::Get,
            url,
            headers: Vec::new(),
            body: None,
            timeout_ms: DEFAULT_HTTP_TIMEOUT_MS,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }

    /// Creates a `POST` request with the given body and default limits.
    pub fn post(url: Url, body: Vec<u8>) -> Self {
        Self {
            method: HttpMethod::Post,
            url,
            headers: Vec::new(),
            body: Some(body),
            timeout_ms: DEFAULT_HTTP_TIMEOUT_MS,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }

    /// Adds a request header. Names and values are validated when the request is sent.
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets the total deadline in milliseconds for the whole send call including redirects (`0` = no deadline).
    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    /// Sets the maximum number of redirects to follow.
    pub fn with_max_redirects(mut self, max_redirects: u8) -> Self {
        self.max_redirects = max_redirects;
        self
    }

    /// Sets the maximum accepted response body size in bytes.
    pub fn with_max_response_bytes(mut self, max_response_bytes: usize) -> Self {
        self.max_response_bytes = max_response_bytes;
        self
    }

    /// Returns the request method.
    pub fn method(&self) -> HttpMethod {
        self.method
    }

    /// Returns the target URL.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Returns the caller-supplied headers.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// Returns the request body, if any.
    pub fn body(&self) -> Option<&[u8]> {
        self.body.as_deref()
    }

    /// Returns the total timeout in milliseconds (`0` = none).
    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    /// Returns the redirect limit.
    pub fn max_redirects(&self) -> u8 {
        self.max_redirects
    }

    /// Returns the response size cap in bytes.
    pub fn max_response_bytes(&self) -> usize {
        self.max_response_bytes
    }

    fn validate(&self) -> Result<(), NetError> {
        validate_http_url(&self.url)?;
        if self.method == HttpMethod::Get && self.body.as_ref().is_some_and(|body| !body.is_empty())
        {
            return Err(invalid("GET requests must not include a request body"));
        }
        for (name, value) in &self.headers {
            validate_header_name(name)?;
            validate_header_value(value)?;
            if is_managed_header(name) {
                return Err(invalid(format!(
                    "header '{name}' is managed by ochart-net and must not be set by the caller"
                )));
            }
        }
        Ok(())
    }
}

/// A received HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// Three-digit HTTP status code.
    pub status: u16,
    /// Response headers in wire order (names keep their original casing).
    pub headers: Vec<(String, String)>,
    /// Complete response body (empty for 204/304).
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Returns the first header value matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        header_value(&self.headers, name)
    }

    /// Decodes the body as UTF-8 text.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Protocol`] when the body is not valid UTF-8.
    pub fn text(&self) -> Result<String, NetError> {
        String::from_utf8(self.body.clone())
            .map_err(|_| protocol("response body is not valid UTF-8"))
    }
}

/// Blocking HTTP/1.1 client with a small keep-alive connection pool.
///
/// `HttpClient` is `Send + Sync`; [`HttpClient::send`] takes `&self` and can be
/// called from several I/O threads. Each call is blocking, so the UI thread must
/// never call it directly.
pub struct HttpClient {
    pool: Mutex<Vec<PooledConn>>,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PoolKey {
    tls: bool,
    host: String,
    port: u16,
}

impl PoolKey {
    fn for_url(url: &Url) -> Self {
        Self {
            tls: url.is_tls(),
            host: url.host.clone(),
            port: url.port,
        }
    }
}

struct PooledConn {
    key: PoolKey,
    conn: Conn,
    idle_since: Instant,
}

impl HttpClient {
    /// Creates a client with an empty connection pool.
    pub fn new() -> Self {
        Self {
            pool: Mutex::new(Vec::new()),
        }
    }

    /// Drops all idle keep-alive connections.
    pub fn clear_idle(&self) {
        let mut pool = self
            .pool
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.clear();
    }

    /// Sends `request`, following up to `max_redirects` redirects, and reads the full response body.
    ///
    /// `timeout_ms` bounds the whole call (connect, TLS handshake, request writes,
    /// response reads and redirects). `cancel` is polled at least every few
    /// milliseconds. Reused keep-alive connections that fail before a response is
    /// received are retried once on a fresh connection.
    ///
    /// # Errors
    ///
    /// Returns [`NetError`] with the appropriate [`NetErrorKind`] for invalid
    /// requests, DNS/connect/I/O failures, timeouts, cancellation, TLS failures,
    /// protocol violations, redirect limit overruns and oversized bodies.
    pub fn send(
        &self,
        request: &HttpRequest,
        cancel: &CancelToken,
    ) -> Result<HttpResponse, NetError> {
        request.validate()?;
        let deadline = deadline_from(request.timeout_ms);
        let mut url = request.url.clone();
        let mut method = request.method;
        let mut body = request.body.clone();
        let mut headers = request.headers.clone();
        let mut redirects: u8 = 0;

        loop {
            let prepared = PreparedRequest {
                method,
                url: &url,
                headers: &headers,
                body: body.as_deref(),
                limits: request,
            };
            let response = self.send_one(&prepared, cancel, deadline)?;
            if !is_redirect_status(response.status) {
                return Ok(response);
            }
            let Some(location) = response.header("location").map(str::to_owned) else {
                return Ok(response);
            };
            if redirects >= request.max_redirects {
                return Err(NetError::new(
                    NetErrorKind::RedirectLimit,
                    format!(
                        "redirect limit of {} exceeded (last status {} to '{}')",
                        request.max_redirects, response.status, location
                    ),
                ));
            }
            let next = url.join(&location)?;
            validate_http_url(&next)?;
            if url.scheme == UrlScheme::Https && next.scheme != UrlScheme::Https {
                return Err(NetError::new(
                    NetErrorKind::Protocol,
                    "refusing to follow a redirect that downgrades https to http",
                ));
            }
            if PoolKey::for_url(&url) != PoolKey::for_url(&next)
                || (url.scheme.is_tls() != next.scheme.is_tls())
            {
                headers.retain(|(name, _)| !is_sensitive_header(name));
            }
            match response.status {
                303 => {
                    method = HttpMethod::Get;
                    body = None;
                }
                301 | 302 if method == HttpMethod::Post => {
                    method = HttpMethod::Get;
                    body = None;
                }
                _ => {}
            }
            url = next;
            redirects += 1;
        }
    }

    fn send_one(
        &self,
        prepared: &PreparedRequest<'_>,
        cancel: &CancelToken,
        deadline: Option<Instant>,
    ) -> Result<HttpResponse, NetError> {
        let key = PoolKey::for_url(prepared.url);
        let mut retried = false;
        loop {
            check_interrupt(deadline, cancel)?;
            let (mut conn, reused) = match self.take_pooled(&key) {
                Some(conn) => (conn, true),
                None => (Conn::connect(prepared.url, deadline, cancel)?, false),
            };
            match exchange(&mut conn, prepared, cancel, deadline) {
                Ok((response, reusable)) => {
                    if reusable {
                        self.put_pooled(key, conn);
                    } else {
                        conn.shutdown();
                    }
                    return Ok(response);
                }
                Err(error) => {
                    conn.shutdown();
                    let retryable = reused
                        && !retried
                        && matches!(
                            error.kind(),
                            NetErrorKind::Io
                                | NetErrorKind::Protocol
                                | NetErrorKind::Closed
                                | NetErrorKind::Handshake
                        );
                    if retryable && !cancel.is_cancelled() {
                        retried = true;
                        continue;
                    }
                    return Err(error);
                }
            }
        }
    }

    fn take_pooled(&self, key: &PoolKey) -> Option<Conn> {
        let mut pool = self
            .pool
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while let Some(index) = pool.iter().position(|entry| &entry.key == key) {
            let entry = pool.remove(index);
            if entry.idle_since.elapsed() <= POOL_IDLE_TIMEOUT {
                return Some(entry.conn);
            }
        }
        None
    }

    fn put_pooled(&self, key: PoolKey, conn: Conn) {
        let mut pool = self
            .pool
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.retain(|entry| entry.key != key && entry.idle_since.elapsed() <= POOL_IDLE_TIMEOUT);
        pool.push(PooledConn {
            key,
            conn,
            idle_since: Instant::now(),
        });
        if pool.len() > POOL_MAX_IDLE {
            let excess = pool.len() - POOL_MAX_IDLE;
            pool.drain(..excess);
        }
    }
}

/// Parsed HTTP response status line and headers.
pub(crate) struct ResponseHead {
    pub(crate) minor_version: u8,
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
}

/// Reads one response head, leaving any bytes after `\r\n\r\n` in `pending`.
pub(crate) fn read_response_head(
    conn: &mut Conn,
    pending: &mut Vec<u8>,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<ResponseHead, NetError> {
    loop {
        if let Some(index) = find_header_end(pending) {
            let head = pending[..index].to_vec();
            pending.drain(..index + 4);
            return parse_response_head(&head);
        }
        if pending.len() > MAX_HEADER_BYTES {
            return Err(protocol(format!(
                "response headers exceed {MAX_HEADER_BYTES} bytes"
            )));
        }
        let mut chunk = [0u8; 4096];
        let count = conn.read(&mut chunk, deadline, cancel)?;
        if count == 0 {
            return Err(protocol(
                "connection closed before the response headers were complete",
            ));
        }
        pending.extend_from_slice(&chunk[..count]);
    }
}

fn find_header_end(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|window| window == b"\r\n\r\n")
}

fn parse_response_head(head: &[u8]) -> Result<ResponseHead, NetError> {
    let text =
        std::str::from_utf8(head).map_err(|_| protocol("response headers are not valid UTF-8"))?;
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| protocol("response status line is missing"))?;
    if status_line.contains(['\r', '\n']) {
        return Err(protocol("response status line contains a bare CR or LF"));
    }
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let minor_version = match version {
        "HTTP/1.1" => 1u8,
        "HTTP/1.0" => 0u8,
        _ => return Err(protocol(format!("unsupported HTTP version '{version}'"))),
    };
    let status_text = parts
        .next()
        .ok_or_else(|| protocol("response status code is missing"))?;
    if status_text.len() != 3 || !status_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(protocol(format!(
            "invalid response status code '{status_text}'"
        )));
    }
    let status: u16 = status_text
        .parse()
        .map_err(|_| protocol("invalid response status code"))?;
    if !(100..=599).contains(&status) {
        return Err(protocol(format!(
            "response status code {status} is out of range"
        )));
    }

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() || line.contains(['\r', '\n']) {
            return Err(protocol("malformed response header line"));
        }
        let Some(colon) = line.find(':') else {
            return Err(protocol("response header line has no ':'"));
        };
        let name = &line[..colon];
        let value = line[colon + 1..].trim_matches([' ', '\t']);
        validate_header_name(name)
            .map_err(|_| protocol(format!("invalid response header name '{name}'")))?;
        if value
            .bytes()
            .any(|byte| (byte < 0x20 && byte != b'\t') || byte == 0x7F)
        {
            return Err(protocol(format!(
                "response header '{name}' contains control characters"
            )));
        }
        if headers.len() >= MAX_HEADERS {
            return Err(protocol(format!(
                "response has more than {MAX_HEADERS} headers"
            )));
        }
        headers.push((name.to_owned(), value.to_owned()));
    }
    Ok(ResponseHead {
        minor_version,
        status,
        headers,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyFraming {
    None,
    ContentLength(usize),
    Chunked,
    UntilClose,
}

/// One outgoing request after redirect adjustments, borrowing caller-owned buffers.
struct PreparedRequest<'a> {
    method: HttpMethod,
    url: &'a Url,
    headers: &'a [(String, String)],
    body: Option<&'a [u8]>,
    limits: &'a HttpRequest,
}

fn exchange(
    conn: &mut Conn,
    prepared: &PreparedRequest<'_>,
    cancel: &CancelToken,
    deadline: Option<Instant>,
) -> Result<(HttpResponse, bool), NetError> {
    let request_bytes = build_request(
        prepared.method,
        prepared.url,
        prepared.headers,
        prepared.body,
    )?;
    conn.write_all(&request_bytes, deadline, cancel)?;

    let mut pending: Vec<u8> = Vec::new();
    let head = loop {
        let head = read_response_head(conn, &mut pending, deadline, cancel)?;
        if head.status == 101 {
            return Err(protocol(
                "unexpected 101 Switching Protocols response to a plain HTTP request",
            ));
        }
        if (100..200).contains(&head.status) {
            continue;
        }
        break head;
    };

    let max_bytes = prepared.limits.max_response_bytes;
    let connection_close = header_contains_token(&head.headers, "connection", "close");
    let mut transfer_tokens: Vec<String> = Vec::new();
    for (name, value) in &head.headers {
        if name.eq_ignore_ascii_case("transfer-encoding") {
            for token in value.split(',') {
                let token = token.trim().to_ascii_lowercase();
                if !token.is_empty() {
                    transfer_tokens.push(token);
                }
            }
        }
    }
    let chunked = !transfer_tokens.is_empty();
    if chunked && (transfer_tokens.len() != 1 || transfer_tokens[0] != "chunked") {
        return Err(protocol(format!(
            "unsupported transfer-encoding '{}'",
            transfer_tokens.join(", ")
        )));
    }
    let content_length = parse_content_length(&head.headers)?;
    if chunked && content_length.is_some() {
        return Err(protocol(
            "response has both Transfer-Encoding and Content-Length",
        ));
    }

    let framing = if head.status == 204 || head.status == 304 {
        BodyFraming::None
    } else if chunked {
        BodyFraming::Chunked
    } else if let Some(length) = content_length {
        let length = usize::try_from(length).map_err(|_| too_large(max_bytes))?;
        if length > max_bytes {
            return Err(too_large(max_bytes));
        }
        BodyFraming::ContentLength(length)
    } else {
        BodyFraming::UntilClose
    };

    let mut leftover = Vec::new();
    let body = match framing {
        BodyFraming::None => {
            leftover = std::mem::take(&mut pending);
            Vec::new()
        }
        BodyFraming::ContentLength(length) => {
            let mut body = Vec::with_capacity(length.min(64 * 1024));
            let take = pending.len().min(length);
            body.extend_from_slice(&pending[..take]);
            pending.drain(..take);
            while body.len() < length {
                let mut chunk = [0u8; 8192];
                let want = (length - body.len()).min(chunk.len());
                let count = conn.read(&mut chunk[..want], deadline, cancel)?;
                if count == 0 {
                    return Err(protocol(
                        "connection closed before the response body was complete",
                    ));
                }
                body.extend_from_slice(&chunk[..count]);
            }
            leftover = std::mem::take(&mut pending);
            body
        }
        BodyFraming::Chunked => read_chunked_body(
            conn,
            &mut pending,
            max_bytes,
            deadline,
            cancel,
            &mut leftover,
        )?,
        BodyFraming::UntilClose => {
            let mut body = std::mem::take(&mut pending);
            if body.len() > max_bytes {
                return Err(too_large(max_bytes));
            }
            loop {
                let mut chunk = [0u8; 8192];
                let count = conn.read(&mut chunk, deadline, cancel)?;
                if count == 0 {
                    break;
                }
                if body.len().saturating_add(count) > max_bytes {
                    return Err(too_large(max_bytes));
                }
                body.extend_from_slice(&chunk[..count]);
            }
            body
        }
    };

    let reusable = head.minor_version == 1
        && !connection_close
        && framing != BodyFraming::UntilClose
        && leftover.is_empty();
    Ok((
        HttpResponse {
            status: head.status,
            headers: head.headers,
            body,
        },
        reusable,
    ))
}

fn parse_content_length(headers: &[(String, String)]) -> Result<Option<u64>, NetError> {
    let mut parsed: Option<u64> = None;
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        for part in value.split(',') {
            let text = part.trim();
            if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(protocol("invalid Content-Length value"));
            }
            let length: u64 = text
                .parse()
                .map_err(|_| protocol("Content-Length is out of range"))?;
            match parsed {
                Some(existing) if existing != length => {
                    return Err(protocol("conflicting Content-Length values"));
                }
                _ => parsed = Some(length),
            }
        }
    }
    Ok(parsed)
}

/// Reads a CRLF-terminated line (without the CRLF) from `pending`/socket.
fn read_line(
    conn: &mut Conn,
    pending: &mut Vec<u8>,
    max_len: usize,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<String, NetError> {
    loop {
        if let Some(index) = pending.windows(2).position(|window| window == b"\r\n") {
            if index > max_len {
                return Err(protocol("chunked framing line exceeds the length limit"));
            }
            let line = &pending[..index];
            let text = std::str::from_utf8(line)
                .map_err(|_| protocol("chunked framing line is not valid UTF-8"))?
                .to_owned();
            pending.drain(..index + 2);
            return Ok(text);
        }
        if pending.len() > max_len + 2 {
            return Err(protocol("chunked framing line exceeds the length limit"));
        }
        let mut chunk = [0u8; 4096];
        let count = conn.read(&mut chunk, deadline, cancel)?;
        if count == 0 {
            return Err(protocol("connection closed inside a chunked response body"));
        }
        pending.extend_from_slice(&chunk[..count]);
    }
}

fn read_exact_pending(
    conn: &mut Conn,
    pending: &mut Vec<u8>,
    length: usize,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<Vec<u8>, NetError> {
    while pending.len() < length {
        let mut chunk = [0u8; 4096];
        let count = conn.read(&mut chunk, deadline, cancel)?;
        if count == 0 {
            return Err(protocol("connection closed inside a chunked response body"));
        }
        pending.extend_from_slice(&chunk[..count]);
    }
    let output = pending[..length].to_vec();
    pending.drain(..length);
    Ok(output)
}

fn read_chunked_body(
    conn: &mut Conn,
    pending: &mut Vec<u8>,
    max_bytes: usize,
    deadline: Option<Instant>,
    cancel: &CancelToken,
    leftover: &mut Vec<u8>,
) -> Result<Vec<u8>, NetError> {
    let mut body: Vec<u8> = Vec::new();
    loop {
        let line = read_line(conn, pending, MAX_CHUNK_LINE_BYTES, deadline, cancel)?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        if size_text.is_empty() || !size_text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(protocol("invalid chunk size"));
        }
        let size = u64::from_str_radix(size_text, 16)
            .map_err(|_| protocol("chunk size is out of range"))?;
        if size == 0 {
            let mut trailer_bytes = 0usize;
            loop {
                let trailer = read_line(conn, pending, MAX_CHUNK_LINE_BYTES, deadline, cancel)?;
                if trailer.is_empty() {
                    break;
                }
                trailer_bytes = trailer_bytes.saturating_add(trailer.len());
                if trailer_bytes > MAX_TRAILER_BYTES {
                    return Err(protocol("chunked trailers exceed the size limit"));
                }
            }
            break;
        }
        let size = usize::try_from(size).map_err(|_| too_large(max_bytes))?;
        if body
            .len()
            .checked_add(size)
            .is_none_or(|total| total > max_bytes)
        {
            return Err(too_large(max_bytes));
        }
        let mut remaining = size;
        while remaining > 0 {
            if pending.is_empty() {
                let mut chunk = [0u8; 8192];
                let count = conn.read(&mut chunk, deadline, cancel)?;
                if count == 0 {
                    return Err(protocol("connection closed inside a chunked response body"));
                }
                pending.extend_from_slice(&chunk[..count]);
            }
            let take = remaining.min(pending.len());
            body.extend_from_slice(&pending[..take]);
            pending.drain(..take);
            remaining -= take;
        }
        let terminator = read_exact_pending(conn, pending, 2, deadline, cancel)?;
        if terminator != b"\r\n" {
            return Err(protocol("chunk data is not terminated by CRLF"));
        }
    }
    *leftover = std::mem::take(pending);
    Ok(body)
}

fn build_request(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<Vec<u8>, NetError> {
    let mut output = Vec::with_capacity(256 + body.map_or(0, <[u8]>::len));
    output.extend_from_slice(method.as_str().as_bytes());
    output.push(b' ');
    output.extend_from_slice(url.path.as_bytes());
    output.extend_from_slice(b" HTTP/1.1\r\n");
    push_header(&mut output, "Host", &url.authority());
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
    {
        push_header(&mut output, "User-Agent", "OChart/0.0");
    }
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("accept"))
    {
        push_header(&mut output, "Accept", "*/*");
    }
    push_header(&mut output, "Connection", "keep-alive");
    if let Some(body) = body {
        push_header(&mut output, "Content-Length", &body.len().to_string());
    }
    for (name, value) in headers {
        validate_header_name(name)?;
        validate_header_value(value)?;
        if is_managed_header(name) {
            return Err(invalid(format!(
                "header '{name}' is managed by ochart-net and must not be set by the caller"
            )));
        }
        output.extend_from_slice(name.as_bytes());
        output.extend_from_slice(b": ");
        output.extend_from_slice(value.as_bytes());
        output.extend_from_slice(b"\r\n");
    }
    output.extend_from_slice(b"\r\n");
    if let Some(body) = body {
        output.extend_from_slice(body);
    }
    Ok(output)
}

fn push_header(output: &mut Vec<u8>, name: &str, value: &str) {
    output.extend_from_slice(name.as_bytes());
    output.extend_from_slice(b": ");
    output.extend_from_slice(value.as_bytes());
    output.extend_from_slice(b"\r\n");
}

fn is_managed_header(name: &str) -> bool {
    [
        "host",
        "connection",
        "content-length",
        "transfer-encoding",
        "upgrade",
    ]
    .iter()
    .any(|managed| name.eq_ignore_ascii_case(managed))
}

fn is_sensitive_header(name: &str) -> bool {
    ["authorization", "proxy-authorization", "cookie"]
        .iter()
        .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn validate_http_url(url: &Url) -> Result<(), NetError> {
    match url.scheme {
        UrlScheme::Http | UrlScheme::Https => {}
        other => {
            return Err(NetError::new(
                NetErrorKind::Unsupported,
                format!(
                    "HTTP client does not support the '{}' scheme",
                    other.as_str()
                ),
            ));
        }
    }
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

fn protocol(message: impl Into<String>) -> NetError {
    NetError::new(NetErrorKind::Protocol, message)
}

fn invalid(message: impl Into<String>) -> NetError {
    NetError::new(NetErrorKind::InvalidRequest, message)
}

fn too_large(max_bytes: usize) -> NetError {
    NetError::new(
        NetErrorKind::ResponseTooLarge,
        format!("response body exceeds the configured limit of {max_bytes} bytes"),
    )
}

#[cfg(test)]
mod tests {
    use super::{BodyFraming, HttpMethod, HttpRequest, build_request, parse_response_head};
    use crate::url::Url;

    #[test]
    fn builds_get_and_post_requests() {
        let url = Url::parse("http://example.com:8080/api/v3/klines?symbol=BTCUSDT").expect("url");
        let get = HttpRequest::get(url.clone()).with_header("X-Test", "1");
        let bytes = build_request(get.method(), &url, get.headers(), get.body()).expect("build");
        let text = String::from_utf8(bytes).expect("utf8");
        assert!(text.starts_with("GET /api/v3/klines?symbol=BTCUSDT HTTP/1.1\r\n"));
        assert!(text.contains("Host: example.com:8080\r\n"));
        assert!(text.contains("User-Agent: OChart/0.0\r\n"));
        assert!(text.contains("X-Test: 1\r\n"));
        assert!(!text.contains("Content-Length"));
        assert!(text.ends_with("\r\n\r\n"));

        let post = HttpRequest::post(url.clone(), b"hello".to_vec());
        let bytes = build_request(post.method(), &url, &[], post.body()).expect("build");
        let text = String::from_utf8(bytes).expect("utf8");
        assert!(text.starts_with("POST /api/v3/klines?symbol=BTCUSDT HTTP/1.1\r\n"));
        assert!(text.contains("Content-Length: 5\r\n"));
        assert!(text.ends_with("\r\n\r\nhello"));

        let default_url = Url::parse("https://example.com/").expect("url");
        let bytes = build_request(HttpMethod::Get, &default_url, &[], None).expect("build");
        assert!(
            String::from_utf8(bytes)
                .expect("utf8")
                .contains("Host: example.com\r\n")
        );
    }

    #[test]
    fn rejects_injected_headers_and_managed_headers() {
        let url = Url::parse("http://example.com/").expect("url");
        let request = HttpRequest::get(url).with_header("X-Bad", "a\r\nInjected: 1");
        assert!(request.validate().is_err());
        let url = Url::parse("http://example.com/").expect("url");
        let request = HttpRequest::get(url).with_header("Host", "evil.example");
        assert!(request.validate().is_err());
        let url = Url::parse("ws://example.com/").expect("url");
        assert_eq!(
            HttpRequest::get(url)
                .validate()
                .expect_err("ws rejected")
                .kind(),
            crate::NetErrorKind::Unsupported
        );
    }

    #[test]
    fn parses_status_lines_and_headers() {
        let head =
            parse_response_head(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-A: b\r\nc: d")
                .expect("parse");
        assert_eq!(head.status, 200);
        assert_eq!(head.minor_version, 1);
        assert_eq!(head.headers.len(), 3);
        assert_eq!(head.headers[1], ("X-A".to_owned(), "b".to_owned()));
        assert!(parse_response_head(b"HTTP/2.0 200 OK").is_err());
        assert!(parse_response_head(b"HTTP/1.1 20 OK").is_err());
        assert!(parse_response_head(b"HTTP/1.1 200 OK\r\nNoColon").is_err());
        assert!(parse_response_head(b"HTTP/1.1 200 OK\r\nBad Name: x").is_err());
        assert!(parse_response_head(b"HTTP/1.0 404 Not Found").is_ok());
        assert!(matches!(BodyFraming::None, BodyFraming::None));
    }
}
