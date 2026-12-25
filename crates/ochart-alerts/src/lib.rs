//! OChart alerts: bar-close price alerts, persisted dedupe state, audit log and signed webhooks.
//!
//! The crate is deliberately small and platform-independent: it owns alert rules, evaluates them
//! **only on closed bars**, persists dedupe/status/log state as versioned JSON, validates webhook
//! URLs against SSRF and delivers HMAC-SHA-256 signed webhooks through `ochart-net`'s blocking
//! HTTP/1.1 client. It performs no UI work, no filesystem I/O, no secret storage and no implicit
//! threads; the application schedules evaluation and webhook delivery on its worker threads.
//!
//! # Module map
//!
//! - [`rule`]: [`AlertRule`], [`AlertSeriesKey`], [`AlertDirection`], [`AlertCondition`],
//!   [`AlertMode`], [`MissedPolicy`] and [`crossing_condition`].
//! - [`engine`]: [`AlertEngine`] - bar-close state machine, persisted statuses, dedupe keys and
//!   log; JSON save/load through [`AlertEngine::to_json`] / [`AlertEngine::from_json`].
//! - [`state`]: serde records (`AlertState`, `RuleStatus`, `DedupeKey`, `AlertLogEntry`,
//!   `DeliveryAttempt`, `DeliveryOutcome`, `AlertEvent`).
//! - [`signing`]: HMAC-SHA-256 signing and verification helpers plus [`WebhookPayload`].
//! - [`ssrf`]: [`validate_webhook_url`] and [`blocked_ip_range`] resolve-then-check policy.
//! - [`webhook`]: [`WebhookSender`] and [`WebhookConfig`] - bounded, signed, redacted delivery.
//! - [`secret`]: [`SecretStore`] trait and in-memory test store.
//! - [`clock`]: wall-clock abstraction ([`AlertClock`]) for deterministic tests.
//! - [`error`]: [`AlertError`], [`WebhookUrlError`], [`BlockedRange`] and [`SignatureError`].
//!
//! # Guarantees
//!
//! - **Bar close only:** the engine API accepts [`ochart_core::ClosedBar`] values only; forming
//!   bars cannot trigger alerts.
//! - **At most one trigger per rule, bar and condition:** dedupe keys are persisted and survive
//!   restarts, so duplicate closed-bar delivery or reprocessing after restart never re-triggers or
//!   re-delivers.
//! - **Secrets never persisted or logged:** rules store only an opaque secret id; logs and
//!   delivery attempts never contain the secret, webhook URL query or response bodies.
//! - **SSRF-safe targets:** http/https only, no userinfo, resolves before every attempt and
//!   rejects non-public ranges unless local endpoints are explicitly allowed; redirects refused.
//! - **One HTTP request per attempt:** every delivery attempt uses a fresh HTTP client, so
//!   `ochart-net`'s pooled stale-connection retry can never duplicate a `POST`.
//! - **Bounded work and state:** at most 1000 rules, 4096 dedupe keys, 512 log entries and 3
//!   delivery attempts; response bodies are capped and never logged.
//!
//! # Example
//!
//! ```
//! use ochart_alerts::{AlertCondition, AlertDirection, AlertEngine, AlertMode, AlertRule, AlertSeriesKey};
//! use ochart_core::{ClosedBar, SeriesKey, Timeframe};
//!
//! let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series");
//! let rule = AlertRule::new(
//!     "btc-above-100",
//!     AlertSeriesKey::from_series_key(&series),
//!     100.0,
//!     AlertDirection::Above,
//! )
//! .expect("valid rule")
//! .with_mode(AlertMode::Once);
//! let mut engine = AlertEngine::new();
//! engine.add_rule(rule).expect("rule added");
//!
//! // First closed bar establishes the baseline without triggering.
//! let baseline = ClosedBar::new(0, 99.0, 99.5, 98.0, 99.0, 1.0).expect("valid bar");
//! assert!(engine.evaluate_closed(&series, &baseline, 60_000).is_empty());
//!
//! // Next closed bar crosses the level and triggers exactly once.
//! let crossed = ClosedBar::new(60_000, 99.0, 102.0, 99.0, 101.0, 2.0).expect("valid bar");
//! let events = engine.evaluate_closed(&series, &crossed, 120_000);
//! assert_eq!(events.len(), 1);
//! assert_eq!(events[0].condition, AlertCondition::CrossAbove);
//! assert_eq!(events[0].price, 101.0);
//!
//! // Duplicate delivery and a simulated restart do not trigger again.
//! assert!(engine.evaluate_closed(&series, &crossed, 120_001).is_empty());
//! let json = engine.to_json().expect("state serializes");
//! let mut restored = AlertEngine::from_json(&json).expect("state reloads");
//! assert!(restored.evaluate_closed(&series, &crossed, 120_002).is_empty());
//! ```
//!
//! See `docs/alerts.md` for the state machine, webhook signing verification snippet and the SSRF
//! policy details.

#![forbid(unsafe_code)]

pub mod clock;
pub mod engine;
pub mod error;
mod redact;
pub mod rule;
pub mod secret;
pub mod signing;
pub mod ssrf;
pub mod state;
pub mod webhook;

pub use clock::{AlertClock, SystemAlertClock};
pub use engine::AlertEngine;
pub use error::{AlertError, BlockedRange, SignatureError, WebhookUrlError};
pub use rule::{
    AlertCondition, AlertDirection, AlertMode, AlertRule, AlertSeriesKey, MAX_RULE_ID_LEN,
    MAX_SECRET_ID_LEN, MissedPolicy, crossing_condition, is_valid_rule_id,
};
pub use secret::{MemorySecretStore, SecretStore};
pub use signing::{
    WEBHOOK_EVENT_ALERT_TRIGGERED, WEBHOOK_PAYLOAD_SCHEMA_VERSION, WEBHOOK_SIGNATURE_HEADER,
    WEBHOOK_SIGNATURE_PREFIX, WEBHOOK_TIMESTAMP_HEADER, WEBHOOK_TIMESTAMP_TOLERANCE_MS,
    WebhookPayload, sign_webhook_body, verify_webhook_signature, verify_webhook_signature_at,
    webhook_mac, webhook_signature, webhook_signing_input,
};
pub use ssrf::{MAX_WEBHOOK_URL_LEN, blocked_ip_range, validate_webhook_url};
pub use state::{
    ALERT_STATE_SCHEMA_VERSION, AlertEvent, AlertLogEntry, AlertLogKind, AlertState, DedupeKey,
    DeliveryAttempt, DeliveryOutcome, MAX_DEDUPE_KEYS, MAX_DELIVERY_DETAIL_LEN, MAX_LOG_ENTRIES,
    MAX_RECORDED_DELIVERY_ATTEMPTS, MAX_RULES, RuleStatus, sanitize_delivery_detail,
};
pub use webhook::{
    WEBHOOK_BACKOFF_BASE_MS, WEBHOOK_CONTENT_TYPE, WEBHOOK_MAX_ATTEMPTS, WEBHOOK_MAX_BACKOFF_MS,
    WEBHOOK_MAX_RESPONSE_BYTES, WEBHOOK_MAX_RESPONSE_LIMIT, WEBHOOK_MAX_TIMEOUT_MS,
    WEBHOOK_TIMEOUT_MS, WebhookConfig, WebhookSender,
};
