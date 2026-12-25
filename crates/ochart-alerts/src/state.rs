//! Persisted alert state records: rule status, dedupe keys, log entries and delivery attempts.
//!
//! All records are serde-enabled. The only persisted structure is [`AlertState`], written by
//! [`crate::AlertEngine::to_json`] and validated by [`AlertState::validate`] on load. Delivery
//! records never contain secrets, webhook URLs or response bodies.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::AlertError;
use crate::redact::{MAX_DETAIL_BYTES, preview};
use crate::rule::{AlertCondition, AlertRule, AlertSeriesKey, is_valid_rule_id};

/// Current schema version of the persisted alert state document.
pub const ALERT_STATE_SCHEMA_VERSION: u32 = 1;
/// Maximum number of alert rules one engine holds.
pub const MAX_RULES: usize = 1000;
/// Maximum number of persisted dedupe keys; the oldest bars are evicted first.
pub const MAX_DEDUPE_KEYS: usize = 4096;
/// Maximum number of retained alert log entries; the oldest entries are evicted first.
pub const MAX_LOG_ENTRIES: usize = 512;
/// Maximum byte length of a delivery detail (transport error or block reason) stored in state.
pub const MAX_DELIVERY_DETAIL_LEN: usize = MAX_DETAIL_BYTES;
/// Maximum number of delivery attempts stored on one log entry.
pub const MAX_RECORDED_DELIVERY_ATTEMPTS: usize = 8;

/// Runtime status of one rule, persisted across restarts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleStatus {
    /// Whether a `Once` rule has fired and is waiting for an explicit re-arm.
    pub once_triggered: bool,
    /// Open time (UTC epoch milliseconds) of the most recently evaluated closed bar.
    pub last_bar_time: Option<i64>,
    /// Close price of the most recently evaluated closed bar.
    pub last_close: Option<f64>,
    /// UTC epoch milliseconds supplied to the evaluation that last triggered this rule.
    pub last_triggered_ms: Option<i64>,
    /// Total number of triggers fired since the rule was added (persisted).
    pub trigger_count: u64,
}

/// Idempotence key for one rule, closed bar open time and crossing condition.
///
/// Field order is deliberate: derived ordering sorts by bar time first (oldest evicted first),
/// then rule id and condition. Serialized as a JSON object with `bar_time`, `rule_id` and
/// `condition`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DedupeKey {
    /// Closed bar open time in UTC epoch milliseconds.
    pub bar_time: i64,
    /// Rule identifier.
    pub rule_id: String,
    /// Crossing condition that fired.
    pub condition: AlertCondition,
}

/// Outcome recorded in the alert log for one rule/bar evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertLogKind {
    /// The rule crossed and triggered.
    Triggered,
    /// The same rule, bar time and condition had already been processed (idempotent duplicate).
    SuppressedDuplicate,
    /// The rule would have crossed while disabled; no trigger was emitted.
    Disabled,
    /// Bars were missed before this bar and `MissedPolicy::IgnoreMissed` skipped the gap.
    MissedOffline,
}

impl AlertLogKind {
    /// Returns the snake_case label also used in JSON.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Triggered => "triggered",
            Self::SuppressedDuplicate => "suppressed_duplicate",
            Self::Disabled => "disabled",
            Self::MissedOffline => "missed_offline",
        }
    }
}

impl fmt::Display for AlertLogKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Outcome of one webhook HTTP attempt.
///
/// None of the variants can carry secrets, webhook URLs or response bodies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryOutcome {
    /// Receiver answered with a 2xx status; the delivery succeeded.
    Success {
        /// HTTP status code (200-299).
        status: u16,
    },
    /// Receiver answered with a non-2xx HTTP status. 5xx responses are retried; 3xx and 4xx are
    /// final.
    HttpStatus(u16),
    /// No usable HTTP response was received (transport failure, timeout, cancellation or a
    /// non-retryable protocol error); the string is a redacted, bounded description.
    TransportError(String),
    /// The request was not sent: SSRF URL policy rejection, redirect refusal, unavailable secret
    /// or missing webhook configuration; the string is a redacted, bounded reason.
    Blocked(String),
}

impl DeliveryOutcome {
    /// Returns `true` for [`DeliveryOutcome::Success`].
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Success { .. })
    }

    /// Returns the HTTP status code when a response was received.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Success { status } | Self::HttpStatus(status) => Some(*status),
            Self::TransportError(_) | Self::Blocked(_) => None,
        }
    }
}

/// Result of one webhook delivery attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryAttempt {
    /// 1-based attempt number within one [`crate::WebhookSender::deliver`] call.
    pub attempt: u32,
    /// Wall-clock UTC epoch milliseconds when the attempt started.
    pub timestamp_ms: i64,
    /// Outcome of the attempt; never contains secrets, URLs or response bodies.
    pub outcome: DeliveryOutcome,
}

impl DeliveryAttempt {
    /// Creates an attempt record.
    pub fn new(attempt: u32, timestamp_ms: i64, outcome: DeliveryOutcome) -> Self {
        Self {
            attempt,
            timestamp_ms,
            outcome,
        }
    }
}

/// One persisted alert log entry.
///
/// `condition` is `Some` for entries tied to a specific crossing condition
/// (`Triggered`, `SuppressedDuplicate`, `Disabled`) and `None` for gap skips (`MissedOffline`).
/// `delivery` is filled by [`crate::AlertEngine::record_delivery`] after the application runs
/// the blocking webhook send on an I/O thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlertLogEntry {
    /// Wall-clock UTC epoch milliseconds when the entry was recorded.
    pub timestamp_ms: i64,
    /// Rule identifier this entry belongs to.
    pub rule_id: String,
    /// Series snapshot at evaluation time.
    pub series: AlertSeriesKey,
    /// Open time (UTC epoch milliseconds) of the closed bar evaluated.
    pub bar_time: i64,
    /// Specific crossing condition, when the outcome relates to one.
    pub condition: Option<AlertCondition>,
    /// Close price of the evaluated bar.
    pub price: f64,
    /// Rule trigger level.
    pub level: f64,
    /// Evaluation outcome.
    pub kind: AlertLogKind,
    /// Webhook delivery attempts for a triggered alert; empty for other kinds or when no webhook
    /// is configured.
    pub delivery: Vec<DeliveryAttempt>,
}

impl AlertLogEntry {
    /// Validates the entry's invariants and bounds.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidState`] when a value is non-finite, the series or rule id is
    /// invalid, the condition does not match the kind, or delivery details exceed their bounds.
    pub fn validate(&self) -> Result<(), AlertError> {
        if !is_valid_rule_id(&self.rule_id) {
            return Err(AlertError::InvalidState(format!(
                "log entry rule id '{}' is not a valid identifier",
                preview(&self.rule_id, 24)
            )));
        }
        self.series
            .validate()
            .map_err(|error| AlertError::InvalidState(format!("log entry series: {error}")))?;
        if !self.price.is_finite() || !self.level.is_finite() {
            return Err(AlertError::InvalidState(
                "log entry price and level must be finite".to_owned(),
            ));
        }
        match (self.kind, self.condition) {
            (AlertLogKind::MissedOffline, Some(_)) => {
                return Err(AlertError::InvalidState(
                    "missed_offline log entries must not carry a crossing condition".to_owned(),
                ));
            }
            (AlertLogKind::MissedOffline, None) => {}
            (_, None) => {
                return Err(AlertError::InvalidState(format!(
                    "{} log entries require a crossing condition",
                    self.kind
                )));
            }
            (_, Some(_)) => {}
        }
        if self.delivery.len() > MAX_RECORDED_DELIVERY_ATTEMPTS {
            return Err(AlertError::InvalidState(format!(
                "log entry has {} delivery attempts; limit is {MAX_RECORDED_DELIVERY_ATTEMPTS}",
                self.delivery.len()
            )));
        }
        for attempt in &self.delivery {
            if attempt.attempt == 0 {
                return Err(AlertError::InvalidState(
                    "delivery attempt numbers start at 1".to_owned(),
                ));
            }
            validate_outcome(&attempt.outcome)?;
        }
        Ok(())
    }
}

fn validate_outcome(outcome: &DeliveryOutcome) -> Result<(), AlertError> {
    match outcome {
        DeliveryOutcome::Success { status } => {
            if !(200..=299).contains(status) {
                return Err(AlertError::InvalidState(format!(
                    "success outcome requires a 2xx status, found {status}"
                )));
            }
        }
        DeliveryOutcome::HttpStatus(status) => {
            if !(100..=599).contains(status) {
                return Err(AlertError::InvalidState(format!(
                    "HTTP status {status} is out of range"
                )));
            }
        }
        DeliveryOutcome::TransportError(detail) | DeliveryOutcome::Blocked(detail) => {
            if detail.len() > MAX_DELIVERY_DETAIL_LEN {
                return Err(AlertError::InvalidState(
                    "delivery detail exceeds the stored length limit".to_owned(),
                ));
            }
            if detail.chars().any(char::is_control) {
                return Err(AlertError::InvalidState(
                    "delivery detail must not contain control characters".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// A triggered alert returned by [`crate::AlertEngine::evaluate_closed`].
///
/// The application uses events to raise in-app/native notifications, optionally play a sound
/// (`sound`) and run the blocking webhook send on an I/O thread via
/// [`crate::WebhookSender::deliver`]. The webhook secret itself is never part of an event; only
/// the rule's `webhook_secret_id` is carried so the worker can look it up in the
/// [`crate::SecretStore`].
#[derive(Clone, PartialEq)]
pub struct AlertEvent {
    /// Rule identifier that triggered.
    pub rule_id: String,
    /// Series of the rule (and of the closed bar).
    pub series: AlertSeriesKey,
    /// Open time (UTC epoch milliseconds) of the closed bar that triggered the alert.
    pub bar_time: i64,
    /// Specific crossing condition that fired.
    pub condition: AlertCondition,
    /// Close price of the triggering bar.
    pub price: f64,
    /// Rule trigger level.
    pub level: f64,
    /// Wall-clock UTC epoch milliseconds passed to `evaluate_closed` for this evaluation.
    pub triggered_at_ms: i64,
    /// Whether the rule requests a sound.
    pub sound: bool,
    /// Optional webhook URL from the rule.
    pub webhook_url: Option<String>,
    /// Optional webhook secret identifier from the rule.
    pub webhook_secret_id: Option<String>,
}

impl AlertEvent {
    /// Returns a human-readable notification message for the event.
    pub fn message(&self) -> String {
        format!(
            "{} {} ({}) alert: close {} crossed {} {}",
            self.series.venue,
            self.series.symbol,
            self.series.timeframe,
            self.price,
            self.condition.verb(),
            self.level
        )
    }
}

impl fmt::Debug for AlertEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AlertEvent")
            .field("rule_id", &self.rule_id)
            .field("series", &self.series)
            .field("bar_time", &self.bar_time)
            .field("condition", &self.condition)
            .field("price", &self.price)
            .field("level", &self.level)
            .field("triggered_at_ms", &self.triggered_at_ms)
            .field("sound", &self.sound)
            .field(
                "webhook_url",
                &self.webhook_url.as_ref().map(|_| "<configured>"),
            )
            .field("webhook_secret_id", &self.webhook_secret_id)
            .finish()
    }
}

/// Complete persisted alert engine state: rules, runtime statuses, dedupe keys and log.
///
/// Serialized as versioned JSON by [`crate::AlertEngine::to_json`]. On load the engine
/// validates this structure and sanitizes harmless stale references (status/dedupe entries for
/// rules that no longer exist are dropped, missing statuses are filled with defaults); hard limit
/// violations are rejected with [`AlertError::InvalidState`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlertState {
    /// Schema version; must equal [`ALERT_STATE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Rule definitions in evaluation order.
    pub rules: Vec<AlertRule>,
    /// Runtime status keyed by rule id.
    pub statuses: BTreeMap<String, RuleStatus>,
    /// Idempotence keys ordered oldest bar first.
    pub dedupe_keys: BTreeSet<DedupeKey>,
    /// Bounded evaluation/delivery log, oldest entry first.
    pub log: Vec<AlertLogEntry>,
}

impl Default for AlertState {
    fn default() -> Self {
        Self {
            schema_version: ALERT_STATE_SCHEMA_VERSION,
            rules: Vec::new(),
            statuses: BTreeMap::new(),
            dedupe_keys: BTreeSet::new(),
            log: Vec::new(),
        }
    }
}

impl AlertState {
    /// Creates an empty state at [`ALERT_STATE_SCHEMA_VERSION`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates the full persisted state strictly.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::UnsupportedSchemaVersion`] for a different schema version and
    /// [`AlertError::InvalidState`] for invalid rules, status/dedupe references to unknown rules,
    /// non-finite values, invalid log entries or exceeded collection limits.
    pub fn validate(&self) -> Result<(), AlertError> {
        if self.schema_version != ALERT_STATE_SCHEMA_VERSION {
            return Err(AlertError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.rules.len() > MAX_RULES {
            return Err(AlertError::InvalidState(format!(
                "state has {} rules; limit is {MAX_RULES}",
                self.rules.len()
            )));
        }
        let mut rule_ids: BTreeSet<&str> = BTreeSet::new();
        for rule in &self.rules {
            rule.validate()
                .map_err(|error| AlertError::InvalidState(rule_state_message(&error)))?;
            if !rule_ids.insert(rule.id.as_str()) {
                return Err(AlertError::InvalidState(format!(
                    "duplicate rule id '{}'",
                    preview(&rule.id, 24)
                )));
            }
        }
        for (id, status) in &self.statuses {
            if !rule_ids.contains(id.as_str()) {
                return Err(AlertError::InvalidState(format!(
                    "status references unknown rule '{}'",
                    preview(id, 24)
                )));
            }
            if status.last_bar_time.is_some() != status.last_close.is_some() {
                return Err(AlertError::InvalidState(format!(
                    "status for rule '{}' has an incomplete baseline",
                    preview(id, 24)
                )));
            }
            if status.last_close.is_some_and(|close| !close.is_finite()) {
                return Err(AlertError::InvalidState(format!(
                    "status for rule '{}' has a non-finite last close",
                    preview(id, 24)
                )));
            }
        }
        if self.dedupe_keys.len() > MAX_DEDUPE_KEYS {
            return Err(AlertError::InvalidState(format!(
                "state has {} dedupe keys; limit is {MAX_DEDUPE_KEYS}",
                self.dedupe_keys.len()
            )));
        }
        for key in &self.dedupe_keys {
            if !rule_ids.contains(key.rule_id.as_str()) {
                return Err(AlertError::InvalidState(format!(
                    "dedupe key references unknown rule '{}'",
                    preview(&key.rule_id, 24)
                )));
            }
        }
        if self.log.len() > MAX_LOG_ENTRIES {
            return Err(AlertError::InvalidState(format!(
                "state has {} log entries; limit is {MAX_LOG_ENTRIES}",
                self.log.len()
            )));
        }
        for entry in &self.log {
            entry.validate()?;
        }
        Ok(())
    }
}

fn rule_state_message(error: &AlertError) -> String {
    match error {
        AlertError::InvalidRule(reason) => format!("rule: {reason}"),
        other => other.to_string(),
    }
}

/// Normalizes a delivery detail string for storage: redacts the secret if present, removes control
/// characters and bounds the byte length to [`MAX_DELIVERY_DETAIL_LEN`].
#[must_use]
pub fn sanitize_delivery_detail(text: &str, secret: Option<&str>) -> String {
    crate::redact::sanitize_detail(text, secret)
}
