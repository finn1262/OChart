//! Live WebSocket subscription description and connection helper.

use ochart_net::{CancelToken, NetError, Url, WebSocket, connect_websocket};

/// Everything needed to open a venue's live candle stream for one series.
///
/// Adapters build this from the series key; callers open it with [LiveSubscription::open],
/// then feed each text message to the adapter's handle_ws_message method. The application
/// owns reconnects, staleness tracking and the keepalive timer (sending the adapter's
/// keepalive message at the returned interval while the socket is idle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSubscription {
    /// WebSocket endpoint, including stream-specific path or query components.
    pub ws_url: Url,
    /// Extra handshake headers (empty for all keyless wave-1 venues).
    pub headers: Vec<(String, String)>,
    /// Text frames sent immediately after the handshake completes, in order.
    pub subscribe_messages: Vec<String>,
    /// Suggested interval in milliseconds between client keepalive messages, when needed.
    pub keepalive_interval_ms: Option<u64>,
}

impl LiveSubscription {
    /// Creates a subscription description.
    pub fn new(
        ws_url: Url,
        headers: Vec<(String, String)>,
        subscribe_messages: Vec<String>,
        keepalive_interval_ms: Option<u64>,
    ) -> Self {
        Self {
            ws_url,
            headers,
            subscribe_messages,
            keepalive_interval_ms,
        }
    }

    /// Connects the WebSocket and sends all subscribe messages.
    ///
    /// The connect timeout bounds DNS, TCP, TLS and the WebSocket upgrade handshake. The
    /// returned socket has no implicit read timeout; pass the same cancel token to cancel
    /// blocking reads.
    ///
    /// # Errors
    ///
    /// Returns a network error from the connect handshake or when sending a subscribe frame.
    pub fn open(
        &self,
        connect_timeout_ms: u64,
        cancel: &CancelToken,
    ) -> Result<WebSocket, NetError> {
        let mut socket =
            connect_websocket(&self.ws_url, &self.headers, connect_timeout_ms, cancel)?;
        for message in &self.subscribe_messages {
            socket.send_text(message)?;
        }
        Ok(socket)
    }
}
