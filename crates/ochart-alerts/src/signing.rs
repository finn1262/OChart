//! Webhook payload signing and verification.
//!
//! Every webhook request carries two headers:
//!
//! - `X-OChart-Timestamp`: the UTC Unix epoch time in milliseconds as a decimal ASCII string.
//! - `X-OChart-Signature`: `sha256=` followed by the lowercase hexadecimal HMAC-SHA-256 of the
//!   timestamp header bytes concatenated directly with the raw request body bytes (no separator,
//!   no newline):
//!
//! ```text
//! message   = timestamp_ascii_bytes || body_bytes
//! signature = "sha256=" || lowercase_hex(HMAC-SHA-256(key = webhook_secret, message))
//! ```
//!
//! SHA-256 and HMAC-SHA-256 come from [`ochart_storage::crypto`] (pure Rust, FIPS 180-4 /
//! RFC 2104). The signature covers the exact body bytes sent on the wire; receivers must verify
//! against the raw body before parsing JSON.

use ochart_storage::crypto::{constant_time_eq, hex_encode, hmac_sha256};
use serde::{Deserialize, Serialize};

use crate::error::{AlertError, SignatureError};
use crate::rule::{AlertCondition, AlertSeriesKey};
use crate::state::AlertEvent;

/// Request header carrying the signing timestamp (Unix epoch milliseconds, decimal).
pub const WEBHOOK_TIMESTAMP_HEADER: &str = "X-OChart-Timestamp";
/// Request header carrying `sha256=<hex>`.
pub const WEBHOOK_SIGNATURE_HEADER: &str = "X-OChart-Signature";
/// Prefix of the signature header value.
pub const WEBHOOK_SIGNATURE_PREFIX: &str = "sha256=";
/// Default receiver freshness tolerance in milliseconds (5 minutes).
pub const WEBHOOK_TIMESTAMP_TOLERANCE_MS: i64 = 5 * 60 * 1000;
/// Schema version of the JSON webhook payload.
pub const WEBHOOK_PAYLOAD_SCHEMA_VERSION: u32 = 1;
/// Value of [`WebhookPayload::event`] for alert triggers.
pub const WEBHOOK_EVENT_ALERT_TRIGGERED: &str = "alert_triggered";

/// Builds the exact byte string that is signed: timestamp bytes followed directly by body bytes.
#[must_use]
pub fn webhook_signing_input(timestamp: &str, body: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(timestamp.len() + body.len());
    input.extend_from_slice(timestamp.as_bytes());
    input.extend_from_slice(body);
    input
}

/// Computes the raw HMAC-SHA-256 authenticator over timestamp bytes plus body bytes.
#[must_use]
pub fn webhook_mac(secret: &str, timestamp: &str, body: &[u8]) -> [u8; 32] {
    hmac_sha256(secret.as_bytes(), &webhook_signing_input(timestamp, body))
}

/// Returns the signature header value `sha256=<hex>` for a timestamp header string and body.
#[must_use]
pub fn webhook_signature(secret: &str, timestamp: &str, body: &[u8]) -> String {
    let mac = webhook_mac(secret, timestamp, body);
    format!("{WEBHOOK_SIGNATURE_PREFIX}{}", hex_encode(&mac))
}

/// Returns the signature header value for a numeric Unix epoch millisecond timestamp.
#[must_use]
pub fn sign_webhook_body(secret: &str, timestamp_ms: i64, body: &[u8]) -> String {
    webhook_signature(secret, &timestamp_ms.to_string(), body)
}

/// Verifies a webhook signature without checking timestamp freshness.
///
/// The `timestamp` argument must be the exact header string that was signed. Returns `false` for
/// malformed signatures, wrong prefixes, invalid hex or a MAC mismatch (compared in constant
/// time). Receivers should also reject stale timestamps; see
/// [`verify_webhook_signature_at`].
#[must_use]
pub fn verify_webhook_signature(
    secret: &str,
    timestamp: &str,
    signature: &str,
    body: &[u8],
) -> bool {
    let Some(provided) = decode_signature(signature) else {
        return false;
    };
    let expected = webhook_mac(secret, timestamp, body);
    constant_time_eq(&expected, &provided)
}

/// Verifies a webhook signature and requires the timestamp to be within `tolerance_ms` of
/// `now_ms`.
///
/// # Errors
///
/// Returns [`SignatureError::MalformedTimestamp`], [`SignatureError::MalformedSignature`],
/// [`SignatureError::StaleTimestamp`] or [`SignatureError::Mismatch`].
pub fn verify_webhook_signature_at(
    secret: &str,
    timestamp: &str,
    signature: &str,
    body: &[u8],
    now_ms: i64,
    tolerance_ms: i64,
) -> Result<(), SignatureError> {
    let parsed: i64 = timestamp
        .parse()
        .map_err(|_| SignatureError::MalformedTimestamp)?;
    let provided = decode_signature(signature).ok_or(SignatureError::MalformedSignature)?;
    let difference = (i128::from(now_ms) - i128::from(parsed)).abs();
    if difference > i128::from(tolerance_ms.max(0)) {
        return Err(SignatureError::StaleTimestamp);
    }
    let expected = webhook_mac(secret, timestamp, body);
    if constant_time_eq(&expected, &provided) {
        Ok(())
    } else {
        Err(SignatureError::Mismatch)
    }
}

fn decode_signature(signature: &str) -> Option<[u8; 32]> {
    let hex = signature.strip_prefix(WEBHOOK_SIGNATURE_PREFIX)?;
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        digest[index] = (high << 4) | low;
    }
    Some(digest)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// JSON body sent to webhook receivers (schema version 1).
///
/// The payload never contains the webhook URL, the secret or any account data: only the alert
/// identity, series, crossing condition, prices, bar time, trigger time and a display message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebhookPayload {
    /// Payload schema version; currently [`WEBHOOK_PAYLOAD_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Event type; currently [`WEBHOOK_EVENT_ALERT_TRIGGERED`].
    pub event: String,
    /// Identifier of the rule that triggered.
    pub rule_id: String,
    /// Series of the alert (venue, symbol and timeframe code).
    pub series: AlertSeriesKey,
    /// Crossing condition that fired.
    pub condition: AlertCondition,
    /// Close price of the triggering bar.
    pub price: f64,
    /// Configured trigger level.
    pub level: f64,
    /// Open time of the triggering bar in UTC epoch milliseconds.
    pub bar_time: i64,
    /// Evaluation timestamp in UTC epoch milliseconds.
    pub triggered_at_ms: i64,
    /// Human-readable alert message.
    pub message: String,
}

impl WebhookPayload {
    /// Builds the payload for a triggered alert event.
    #[must_use]
    pub fn from_event(event: &AlertEvent) -> Self {
        Self {
            schema_version: WEBHOOK_PAYLOAD_SCHEMA_VERSION,
            event: WEBHOOK_EVENT_ALERT_TRIGGERED.to_owned(),
            rule_id: event.rule_id.clone(),
            series: event.series.clone(),
            condition: event.condition,
            price: event.price,
            level: event.level,
            bar_time: event.bar_time,
            triggered_at_ms: event.triggered_at_ms,
            message: event.message(),
        }
    }

    /// Serializes the payload to compact UTF-8 JSON bytes; these exact bytes are signed and sent.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::Serialization`] if JSON encoding fails.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, AlertError> {
        serde_json::to_vec(self).map_err(|error| AlertError::Serialization(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "ochart-test-secret";
    const TIMESTAMP: &str = "1700000000000";
    const BODY: &[u8] = br#"{"event":"alert_triggered","rule_id":"r1"}"#;
    // Independently computed with .NET System.Security.Cryptography.HMACSHA256 over
    // UTF8("1700000000000") || BODY with key UTF8("ochart-test-secret").
    const EXPECTED: &str = "58c8af29853eac57ac2361cc551216e14dcfd975829c3856f7293da5c88942b4";

    #[test]
    fn signature_matches_independent_hmac_vector() {
        // gitleaks:allow
        let expected = format!("sha256={EXPECTED}");
        assert_eq!(webhook_signature(SECRET, TIMESTAMP, BODY), expected);
        assert_eq!(sign_webhook_body(SECRET, 1_700_000_000_000, BODY), expected);
        assert_eq!(hex_encode(&webhook_mac(SECRET, TIMESTAMP, BODY)), EXPECTED);
    }

    #[test]
    fn verification_accepts_valid_and_rejects_tampering() {
        let signature = webhook_signature(SECRET, TIMESTAMP, BODY);
        assert!(verify_webhook_signature(
            SECRET, TIMESTAMP, &signature, BODY
        ));
        // Uppercase hex is accepted.
        assert!(verify_webhook_signature(
            SECRET,
            TIMESTAMP,
            &signature.to_uppercase().replace("SHA256=", "sha256="),
            BODY
        ));
        // Wrong secret.
        assert!(!verify_webhook_signature(
            "other", TIMESTAMP, &signature, BODY
        ));
        // Wrong timestamp.
        assert!(!verify_webhook_signature(
            SECRET,
            "1700000000001",
            &signature,
            BODY
        ));
        // Wrong body.
        assert!(!verify_webhook_signature(
            SECRET, TIMESTAMP, &signature, b"{}"
        ));
        // Missing prefix, wrong length, non-hex.
        assert!(!verify_webhook_signature(SECRET, TIMESTAMP, EXPECTED, BODY));
        assert!(!verify_webhook_signature(
            SECRET,
            TIMESTAMP,
            "sha256=abcd",
            BODY
        ));
        assert!(!verify_webhook_signature(
            SECRET,
            TIMESTAMP,
            &format!("sha256={}", "z".repeat(64)),
            BODY
        ));
    }

    #[test]
    fn timestamp_tolerance_and_format_errors() {
        let signature = webhook_signature(SECRET, TIMESTAMP, BODY);
        assert_eq!(
            verify_webhook_signature_at(
                SECRET,
                TIMESTAMP,
                &signature,
                BODY,
                1_700_000_000_000 + 300_000,
                300_000
            ),
            Ok(())
        );
        assert_eq!(
            verify_webhook_signature_at(
                SECRET,
                TIMESTAMP,
                &signature,
                BODY,
                1_700_000_000_000 + 300_001,
                300_000
            ),
            Err(SignatureError::StaleTimestamp)
        );
        assert_eq!(
            verify_webhook_signature_at(
                SECRET,
                "not-a-number",
                &signature,
                BODY,
                1_700_000_000_000,
                300_000
            ),
            Err(SignatureError::MalformedTimestamp)
        );
        assert_eq!(
            verify_webhook_signature_at(
                SECRET,
                TIMESTAMP,
                "sha256=00",
                BODY,
                1_700_000_000_000,
                300_000
            ),
            Err(SignatureError::MalformedSignature)
        );
        assert_eq!(
            verify_webhook_signature_at(
                "wrong",
                TIMESTAMP,
                &signature,
                BODY,
                1_700_000_000_000,
                300_000
            ),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn signing_input_is_exact_timestamp_bytes_then_body() {
        let input = webhook_signing_input("123", b"abc");
        assert_eq!(input, b"123abc");
        assert_eq!(WEBHOOK_TIMESTAMP_HEADER, "X-OChart-Timestamp");
        assert_eq!(WEBHOOK_SIGNATURE_HEADER, "X-OChart-Signature");
        assert_eq!(WEBHOOK_SIGNATURE_PREFIX, "sha256=");
    }
}
