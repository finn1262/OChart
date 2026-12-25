//! OChart networking layer: own HTTP/1.1 and RFC 6455 WebSocket clients over Windows SChannel TLS.
//!
//! `ochart-net` is a blocking, thread-per-connection toolkit. It never spawns
//! threads or touches the UI; callers run requests and socket reads on I/O
//! threads and communicate results through channels. Every blocking operation
//! observes a [`CancelToken`] and a deadline, treats all network bytes as
//! untrusted input, and bounds headers, bodies, frames and reassembled messages.
//!
//! # Modules
//!
//! - [`Url`] / [`UrlScheme`]: strict URL parsing for `http`, `https`, `ws`, `wss`.
//! - [`HttpClient`] / [`HttpRequest`] / [`HttpResponse`]: HTTP/1.1 `GET`/`POST`,
//!   keep-alive pooling, `Content-Length`, chunked and close-delimited bodies,
//!   bounded redirects, timeouts, cancellation and response size caps.
//! - [`connect_websocket`] / [`WebSocket`] / [`WsMessage`]: RFC 6455 client with
//!   handshake validation, masking, fragmentation, ping/pong, close codes and
//!   frame/message size caps.
//! - [`TlsStream`]: blocking TLS over SChannel with always-on certificate and
//!   host-name validation; `unsafe` FFI is confined to `tls.rs` and `random.rs`.
//! - [`RetryPolicy`], [`RateLimiter`], [`CancelToken`]: retry/backoff with
//!   injectable jitter, token-bucket rate limiting with injectable clock and
//!   waiter, and cooperative cancellation.
//!
//! HTTP clients return non-2xx responses as values so callers can read status
//! and headers; transport, protocol, timeout and cancellation failures are
//! [`NetError`] values carrying a stable [`NetErrorKind`].
//!
//! # Example
//!
//! ```no_run
//! use ochart_net::{CancelToken, HttpClient, HttpRequest, Url};
//!
//! fn fetch() -> Result<String, ochart_net::NetError> {
//!     let url = Url::parse("https://data-api.binance.vision/api/v3/time")?;
//!     let request = HttpRequest::get(url).with_timeout_ms(15_000);
//!     let client = HttpClient::new();
//!     let response = client.send(&request, &CancelToken::new())?;
//!     if response.status != 200 {
//!         return Err(ochart_net::NetError::new(
//!             ochart_net::NetErrorKind::Protocol,
//!             format!("unexpected HTTP status {}", response.status),
//!         ));
//!     }
//!     response.text()
//! }
//! ```
//!
//! ```no_run
//! use ochart_net::{CancelToken, Url, WsMessage, connect_websocket};
//!
//! fn next_message() -> Result<WsMessage, ochart_net::NetError> {
//!     let url = Url::parse("wss://data-stream.binance.vision/ws/btcusdt@kline_1m")?;
//!     let cancel = CancelToken::new();
//!     let mut socket = connect_websocket(&url, &[], 15_000, &cancel)?;
//!     let message = socket.read_message()?;
//!     socket.close()?;
//!     Ok(message)
//! }
//! ```

mod base64;
mod cancel;
mod error;
mod header;
pub mod http;
mod random;
mod rate_limit;
mod retry;
mod sha1;
mod tls;
mod transport;
mod url;
pub mod ws;

pub use cancel::CancelToken;
pub use error::{NetError, NetErrorKind};
pub use http::{
    DEFAULT_HTTP_TIMEOUT_MS, DEFAULT_MAX_REDIRECTS, DEFAULT_MAX_RESPONSE_BYTES, HttpClient,
    HttpMethod, HttpRequest, HttpResponse,
};
pub use rate_limit::{Clock, RateLimiter, SystemClock, SystemWaiter, Waiter};
pub use retry::{JitterSource, RetryPolicy, XorShift64};
pub use tls::TlsStream;
pub use url::{Url, UrlScheme};
pub use ws::{
    DEFAULT_WS_CONNECT_TIMEOUT_MS, DEFAULT_WS_MAX_FRAME_PAYLOAD_BYTES,
    DEFAULT_WS_MAX_MESSAGE_BYTES, MAX_WS_CONTROL_PAYLOAD_BYTES, WebSocket, WsConfig, WsMessage,
    connect_websocket, connect_websocket_with_config,
};
