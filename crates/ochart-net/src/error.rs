//! Error types for the OChart networking layer.

use std::fmt;

/// Broad category of a [`NetError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetErrorKind {
    /// Malformed or unsupported URL.
    InvalidUrl,
    /// Caller supplied an invalid request, header or configuration value.
    InvalidRequest,
    /// Feature or URL scheme is not supported by this client.
    Unsupported,
    /// DNS resolution failed.
    Dns,
    /// TCP connection attempt failed.
    Connect,
    /// Underlying socket or OS I/O error.
    Io,
    /// Operation exceeded its deadline.
    Timeout,
    /// Operation was cancelled through a [`crate::CancelToken`].
    Cancelled,
    /// TLS handshake, certificate validation or record protection error.
    Tls,
    /// Peer violated the HTTP/1.1 or WebSocket protocol.
    Protocol,
    /// Redirect limit exceeded or a redirect was refused.
    RedirectLimit,
    /// HTTP response body exceeded the configured size limit.
    ResponseTooLarge,
    /// WebSocket frame or reassembled message exceeded the configured size limit.
    FrameTooLarge,
    /// WebSocket opening handshake failed.
    Handshake,
    /// Connection or WebSocket was closed.
    Closed,
    /// OS cryptographic primitive (secure randomness) failed.
    Internal,
}

impl NetErrorKind {
    fn label(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid url",
            Self::InvalidRequest => "invalid request",
            Self::Unsupported => "unsupported",
            Self::Dns => "dns",
            Self::Connect => "connect",
            Self::Io => "io",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Tls => "tls",
            Self::Protocol => "protocol",
            Self::RedirectLimit => "redirect",
            Self::ResponseTooLarge => "response too large",
            Self::FrameTooLarge => "frame too large",
            Self::Handshake => "handshake",
            Self::Closed => "closed",
            Self::Internal => "internal",
        }
    }
}

/// Error returned by every fallible operation in `ochart-net`.
///
/// Errors carry a stable [`NetErrorKind`] for programmatic handling and a
/// human-readable message that never contains credentials or payload bodies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetError {
    kind: NetErrorKind,
    message: String,
}

impl NetError {
    /// Creates an error with the given kind and message.
    pub fn new(kind: NetErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Returns the broad category of this error.
    pub fn kind(&self) -> NetErrorKind {
        self.kind
    }

    /// Returns the human-readable detail message.
    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn io(error: std::io::Error) -> Self {
        Self::new(NetErrorKind::Io, format!("socket i/o error: {error}"))
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(NetErrorKind::Cancelled, "operation was cancelled")
    }

    pub(crate) fn timeout() -> Self {
        Self::new(NetErrorKind::Timeout, "operation timed out")
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.kind.label(), self.message)
    }
}

impl std::error::Error for NetError {}
