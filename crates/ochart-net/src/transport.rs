//! TCP connection helpers and the plain/TLS connection abstraction shared by the HTTP and WebSocket clients.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::cancel::CancelToken;
use crate::error::{NetError, NetErrorKind};
use crate::tls::TlsStream;
use crate::url::Url;

/// Socket read/write timeout slice; blocking loops wake at least this often to
/// check cancellation and deadlines.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(20);
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Converts a millisecond timeout into an absolute deadline (`None` when zero = no timeout).
pub(crate) fn deadline_from(timeout_ms: u64) -> Option<Instant> {
    if timeout_ms == 0 {
        None
    } else {
        Instant::now().checked_add(Duration::from_millis(timeout_ms))
    }
}

/// Returns an error if cancellation was requested or the deadline has passed.
pub(crate) fn check_interrupt(
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<(), NetError> {
    if cancel.is_cancelled() {
        return Err(NetError::cancelled());
    }
    if let Some(limit) = deadline
        && Instant::now() >= limit
    {
        return Err(NetError::timeout());
    }
    Ok(())
}

/// Opens a TCP connection to `host:port`, honouring an optional deadline and cancellation.
pub(crate) fn connect_tcp(
    host: &str,
    port: u16,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<TcpStream, NetError> {
    check_interrupt(deadline, cancel)?;
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|error| {
            NetError::new(
                NetErrorKind::Dns,
                format!("failed to resolve '{host}:{port}': {error}"),
            )
        })?
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err(NetError::new(
            NetErrorKind::Dns,
            format!("no addresses resolved for '{host}:{port}'"),
        ));
    }

    let mut last_error: Option<NetError> = None;
    for address in addresses {
        check_interrupt(deadline, cancel)?;
        let attempt_timeout = match deadline {
            Some(limit) => limit.saturating_duration_since(Instant::now()),
            None => DEFAULT_CONNECT_TIMEOUT,
        };
        if attempt_timeout.is_zero() {
            return Err(NetError::timeout());
        }
        match TcpStream::connect_timeout(&address, attempt_timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(POLL_INTERVAL));
                let _ = stream.set_write_timeout(Some(POLL_INTERVAL));
                return Ok(stream);
            }
            Err(error) => {
                if deadline.is_some_and(|limit| Instant::now() >= limit) {
                    return Err(NetError::timeout());
                }
                last_error = Some(NetError::new(
                    NetErrorKind::Connect,
                    format!("failed to connect to {address}: {error}"),
                ));
            }
        }
    }
    Err(last_error.unwrap_or_else(NetError::timeout))
}

/// Reads from a polling TCP stream, retrying short timeouts until data arrives, the
/// connection closes (`Ok(0)`) or the deadline/cancellation fires.
pub(crate) fn read_tcp(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<usize, NetError> {
    loop {
        check_interrupt(deadline, cancel)?;
        match stream.read(buffer) {
            Ok(count) => return Ok(count),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) if error.kind() == ErrorKind::ConnectionAborted => return Ok(0),
            Err(error) => return Err(NetError::io(error)),
        }
    }
}

/// Writes all bytes to a polling TCP stream, checking cancellation and the deadline
/// between short write attempts.
pub(crate) fn write_all_tcp(
    stream: &mut TcpStream,
    mut data: &[u8],
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<(), NetError> {
    while !data.is_empty() {
        check_interrupt(deadline, cancel)?;
        match stream.write(data) {
            Ok(0) => {
                return Err(NetError::new(
                    NetErrorKind::Io,
                    "socket write returned zero bytes",
                ));
            }
            Ok(count) => data = &data[count..],
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return Err(NetError::io(error)),
        }
    }
    Ok(())
}

/// A blocking plaintext or TLS connection.
pub(crate) enum Conn {
    Plain(TcpStream),
    Tls(TlsStream),
}

impl Conn {
    /// Connects to `url`, performing the SChannel handshake for `https`/`wss`.
    pub(crate) fn connect(
        url: &Url,
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<Self, NetError> {
        let stream = connect_tcp(&url.host, url.port, deadline, cancel)?;
        if url.is_tls() {
            TlsStream::handshake(stream, &url.host, deadline, cancel).map(Conn::Tls)
        } else {
            Ok(Conn::Plain(stream))
        }
    }

    pub(crate) fn read(
        &mut self,
        buffer: &mut [u8],
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<usize, NetError> {
        match self {
            Self::Plain(stream) => read_tcp(stream, buffer, deadline, cancel),
            Self::Tls(stream) => stream.read(buffer, deadline, cancel),
        }
    }

    pub(crate) fn write_all(
        &mut self,
        data: &[u8],
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<(), NetError> {
        match self {
            Self::Plain(stream) => write_all_tcp(stream, data, deadline, cancel),
            Self::Tls(stream) => stream.write_all(data, deadline, cancel),
        }
    }

    /// Best-effort graceful shutdown (TLS close_notify or TCP close).
    pub(crate) fn shutdown(&mut self) {
        match self {
            Self::Plain(stream) => {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            Self::Tls(stream) => stream.shutdown(),
        }
    }
}
