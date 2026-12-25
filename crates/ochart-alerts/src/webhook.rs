//! Signed webhook delivery over `ochart-net`'s HTTP/1.1 client.
//!
//! [`WebhookSender::deliver`] performs the blocking network work for one triggered alert and
//! must run on an I/O thread, never on the UI thread. Each delivery:
//!
//! 1. Resolves the webhook secret through [`SecretStore`] (never persisted, never logged).
//! 2. Encodes the [`WebhookPayload`] JSON body once.
//! 3. For every attempt: validates the URL with [`validate_webhook_url`] immediately before
//!    sending (resolve-then-check), signs `timestamp || body` with HMAC-SHA-256, and sends one
//!    HTTP/1.1 `POST` with:
//!    - `X-OChart-Timestamp: <unix ms>`
//!    - `X-OChart-Signature: sha256=<hex>`
//!    - `Content-Type: application/json`
//!    - a 10 s total timeout (default), zero redirects and a bounded response body.
//!
//! ## Exactly one HTTP request per attempt
//!
//! `ochart-net`'s pooled `HttpClient` transparently retries a request once when a reused
//! keep-alive connection fails with a protocol/I/O error; for a `POST` that could duplicate a
//! delivery. To guarantee that one delivery attempt issues exactly one HTTP request, the sender
//! creates a **fresh** `HttpClient` for every attempt and owns the retry loop itself.
//!
//! ## Retry policy
//!
//! At most [`WEBHOOK_MAX_ATTEMPTS`] (3) attempts per delivery with exponential backoff from
//! [`WEBHOOK_BACKOFF_BASE_MS`] (500 ms, 1 s, ... capped at [`WEBHOOK_MAX_BACKOFF_MS`]):
//!
//! | Outcome | Retry? |
//! |---|---|
//! | 2xx | No, success |
//! | 3xx (with or without `Location`) | No; redirects are refused |
//! | 4xx (including 408 and 429) | No |
//! | 5xx | Yes, while attempts remain |
//! | DNS / connect / I/O / timeout / TLS / connection-closed errors | Yes, while attempts remain |
//! | Protocol errors, oversized responses, cancellation, blocked URLs, missing secrets | No |
//!
//! Attempt details stored in the delivery log are redacted (any occurrence of the secret is
//! replaced), stripped of control characters and bounded in length. Response bodies are never
//! read into the log.

use std::thread;
use std::time::{Duration, Instant};

use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError, NetErrorKind};

use crate::clock::AlertClock;
use crate::error::{AlertError, WebhookUrlError};
use crate::redact::sanitize_detail;
use crate::secret::SecretStore;
use crate::signing::{
    WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER, WebhookPayload, webhook_signature,
};
use crate::ssrf::validate_webhook_url;
use crate::state::{AlertEvent, DeliveryAttempt, DeliveryOutcome};

/// Default per-attempt HTTP timeout in milliseconds (10 seconds).
pub const WEBHOOK_TIMEOUT_MS: u64 = 10_000;
/// Maximum per-attempt HTTP timeout accepted by [`WebhookConfig::validate`] (60 seconds).
pub const WEBHOOK_MAX_TIMEOUT_MS: u64 = 60_000;
/// Default maximum number of attempts per webhook delivery.
pub const WEBHOOK_MAX_ATTEMPTS: u32 = 3;
/// Default base backoff in milliseconds before the first retry (doubles per retry).
pub const WEBHOOK_BACKOFF_BASE_MS: u64 = 500;
/// Upper bound on any single retry delay in milliseconds.
pub const WEBHOOK_MAX_BACKOFF_MS: u64 = 8_000;
/// Default maximum response body bytes read per attempt (64 KiB).
pub const WEBHOOK_MAX_RESPONSE_BYTES: usize = 64 * 1024;
/// Maximum response body cap accepted by [`WebhookConfig::validate`] (1 MiB).
pub const WEBHOOK_MAX_RESPONSE_LIMIT: usize = 1024 * 1024;
/// `Content-Type` header value sent with webhook requests.
pub const WEBHOOK_CONTENT_TYPE: &str = "application/json";

/// Configuration of a [`WebhookSender`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookConfig {
    /// Total timeout in milliseconds for each HTTP attempt (default 10 000, 1..=60 000).
    pub timeout_ms: u64,
    /// Maximum attempts per delivery, including the first (default 3, 1..=3).
    pub max_attempts: u32,
    /// Base backoff in milliseconds; the delay after failed attempt `n` is
    /// `min(backoff_base_ms * 2^(n-1), WEBHOOK_MAX_BACKOFF_MS)`. Default 500.
    pub backoff_base_ms: u64,
    /// Whether loopback/private/link-local/multicast and other non-public webhook targets are
    /// allowed. Defaults to `false`; only the user's explicit "allow local webhook endpoints"
    /// setting may turn it on.
    pub allow_local: bool,
    /// Maximum response body bytes read per attempt (default 64 KiB, 1..=1 MiB).
    pub max_response_bytes: usize,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            timeout_ms: WEBHOOK_TIMEOUT_MS,
            max_attempts: WEBHOOK_MAX_ATTEMPTS,
            backoff_base_ms: WEBHOOK_BACKOFF_BASE_MS,
            allow_local: false,
            max_response_bytes: WEBHOOK_MAX_RESPONSE_BYTES,
        }
    }
}

impl WebhookConfig {
    /// Validates configuration bounds.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidConfig`] when `max_attempts` is not in `1..=3`,
    /// `timeout_ms` is zero or above 60 s, or `max_response_bytes` is zero or above 1 MiB.
    pub fn validate(&self) -> Result<(), AlertError> {
        if self.max_attempts == 0 || self.max_attempts > WEBHOOK_MAX_ATTEMPTS {
            return Err(AlertError::InvalidConfig(format!(
                "max_attempts must be between 1 and {WEBHOOK_MAX_ATTEMPTS}"
            )));
        }
        if self.timeout_ms == 0 || self.timeout_ms > WEBHOOK_MAX_TIMEOUT_MS {
            return Err(AlertError::InvalidConfig(format!(
                "timeout_ms must be between 1 and {WEBHOOK_MAX_TIMEOUT_MS}"
            )));
        }
        if self.max_response_bytes == 0 || self.max_response_bytes > WEBHOOK_MAX_RESPONSE_LIMIT {
            return Err(AlertError::InvalidConfig(format!(
                "max_response_bytes must be between 1 and {WEBHOOK_MAX_RESPONSE_LIMIT}"
            )));
        }
        Ok(())
    }
}

/// Blocking signed-webhook sender with bounded retries.
///
/// Construct with [`WebhookSender::new`] for secure defaults or
/// [`WebhookSender::with_config`] for explicit settings. The sender is stateless and `Send +
/// Sync`; every call to [`WebhookSender::deliver`] uses fresh HTTP clients and can be made from
/// any I/O worker thread.
#[derive(Clone, Debug, Default)]
pub struct WebhookSender {
    config: WebhookConfig,
}

impl WebhookSender {
    /// Creates a sender with defaults: 10 s timeout, 3 attempts, 500 ms base backoff, local
    /// targets blocked and a 64 KiB response cap.
    #[must_use]
    pub fn new() -> Self {
        Self {
            config: WebhookConfig::default(),
        }
    }

    /// Creates a sender with an explicit configuration after validating it.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidConfig`] when the configuration is out of bounds.
    pub fn with_config(config: WebhookConfig) -> Result<Self, AlertError> {
        config.validate()?;
        Ok(Self { config })
    }

    /// Returns the sender configuration.
    #[must_use]
    pub fn config(&self) -> &WebhookConfig {
        &self.config
    }

    /// Returns the backoff delay in milliseconds after `failed_attempt` (1-based) failed.
    #[must_use]
    pub fn retry_delay_ms(&self, failed_attempt: u32) -> u64 {
        if failed_attempt == 0 {
            return 0;
        }
        let exponent = failed_attempt.saturating_sub(1).min(20);
        self.config
            .backoff_base_ms
            .saturating_mul(1u64 << exponent)
            .min(WEBHOOK_MAX_BACKOFF_MS)
    }

    /// Delivers the webhook configured on `event` and returns every attempt made.
    ///
    /// Returns an empty vector when the event's rule has no `webhook_url` (nothing to deliver).
    /// Otherwise at least one [`DeliveryAttempt`] is returned, including blocked deliveries
    /// (SSRF policy, redirect refusal, missing/empty secret) and retry sequences. This function
    /// performs blocking network I/O; call it from an I/O worker thread and record the result
    /// with [`crate::AlertEngine::record_delivery`].
    ///
    /// `cancel` is observed by `ochart-net` during HTTP attempts and by the backoff sleep
    /// between attempts.
    pub fn deliver(
        &self,
        event: &AlertEvent,
        secrets: &dyn SecretStore,
        clock: &dyn AlertClock,
        cancel: &CancelToken,
    ) -> Vec<DeliveryAttempt> {
        let Some(url) = event.webhook_url.as_deref() else {
            return Vec::new();
        };
        let mut attempts = Vec::new();
        let Some(secret_id) = event.webhook_secret_id.as_deref() else {
            attempts.push(DeliveryAttempt::new(
                1,
                clock.now_unix_ms(),
                DeliveryOutcome::Blocked("webhook secret id is missing".to_owned()),
            ));
            return attempts;
        };
        let Some(secret) = secrets.get_secret(secret_id) else {
            attempts.push(DeliveryAttempt::new(
                1,
                clock.now_unix_ms(),
                DeliveryOutcome::Blocked("webhook secret is not available".to_owned()),
            ));
            return attempts;
        };
        if secret.is_empty() {
            attempts.push(DeliveryAttempt::new(
                1,
                clock.now_unix_ms(),
                DeliveryOutcome::Blocked("webhook secret is empty".to_owned()),
            ));
            return attempts;
        }
        let Ok(payload) = WebhookPayload::from_event(event).to_json_bytes() else {
            attempts.push(DeliveryAttempt::new(
                1,
                clock.now_unix_ms(),
                DeliveryOutcome::Blocked("webhook payload could not be encoded".to_owned()),
            ));
            return attempts;
        };

        let mut attempt_number: u32 = 1;
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let started_ms = clock.now_unix_ms();
            let target = match validate_webhook_url(url, self.config.allow_local) {
                Ok(target) => target,
                Err(error) => {
                    attempts.push(DeliveryAttempt::new(
                        attempt_number,
                        started_ms,
                        DeliveryOutcome::Blocked(blocked_reason(&error)),
                    ));
                    break;
                }
            };
            let timestamp = started_ms.to_string();
            let signature = webhook_signature(&secret, &timestamp, &payload);
            let request = HttpRequest::post(target, payload.clone())
                .with_header(WEBHOOK_TIMESTAMP_HEADER, timestamp)
                .with_header(WEBHOOK_SIGNATURE_HEADER, signature)
                .with_header("Content-Type", WEBHOOK_CONTENT_TYPE)
                .with_timeout_ms(self.config.timeout_ms)
                .with_max_redirects(0)
                .with_max_response_bytes(self.config.max_response_bytes);

            // Fresh client per attempt: guarantees exactly one HTTP request per attempt even if
            // a pooled connection would have been retried transparently by ochart-net.
            let client = HttpClient::new();
            let (outcome, retryable) = classify_result(client.send(&request, cancel), &secret);
            attempts.push(DeliveryAttempt::new(attempt_number, started_ms, outcome));

            if !retryable || attempt_number >= self.config.max_attempts {
                break;
            }
            let delay_ms = self.retry_delay_ms(attempt_number);
            if delay_ms > 0 {
                sleep_with_cancel(delay_ms, cancel);
            }
            if cancel.is_cancelled() {
                break;
            }
            attempt_number = attempt_number.saturating_add(1);
        }
        attempts
    }
}

fn blocked_reason(error: &WebhookUrlError) -> String {
    sanitize_detail(&error.to_string(), None)
}

fn classify_result(
    result: Result<HttpResponse, NetError>,
    secret: &str,
) -> (DeliveryOutcome, bool) {
    match result {
        Ok(response) => {
            let status = response.status;
            if (200..=299).contains(&status) {
                (DeliveryOutcome::Success { status }, false)
            } else {
                (
                    DeliveryOutcome::HttpStatus(status),
                    (500..=599).contains(&status),
                )
            }
        }
        Err(error) => match error.kind() {
            NetErrorKind::RedirectLimit => (
                DeliveryOutcome::Blocked(sanitize_detail(
                    "redirect refused (redirects are disabled for webhooks)",
                    Some(secret),
                )),
                false,
            ),
            NetErrorKind::Cancelled => (
                DeliveryOutcome::TransportError(sanitize_detail("request cancelled", Some(secret))),
                false,
            ),
            kind => {
                let detail = sanitize_detail(&error.to_string(), Some(secret));
                (
                    DeliveryOutcome::TransportError(detail),
                    is_retryable_transport_error(kind),
                )
            }
        },
    }
}

/// Transport failure kinds that are safe to retry: the request never produced a usable HTTP
/// response. Protocol violations, oversized responses, redirect refusals, invalid requests and
/// cancellations are deliberately excluded.
fn is_retryable_transport_error(kind: NetErrorKind) -> bool {
    matches!(
        kind,
        NetErrorKind::Dns
            | NetErrorKind::Connect
            | NetErrorKind::Io
            | NetErrorKind::Timeout
            | NetErrorKind::Tls
            | NetErrorKind::Closed
    )
}

fn sleep_with_cancel(delay_ms: u64, cancel: &CancelToken) {
    let deadline = Instant::now() + Duration::from_millis(delay_ms);
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return;
        };
        if remaining.is_zero() {
            return;
        }
        thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}
