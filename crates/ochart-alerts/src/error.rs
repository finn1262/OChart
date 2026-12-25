//! Error types for alert rules, engine state, webhook URL validation and signatures.

use std::fmt;
use std::net::IpAddr;

/// Error returned by alert rule validation, engine operations and state (de)serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertError {
    /// A rule definition failed validation; the payload is a bounded, secret-free reason.
    InvalidRule(String),
    /// A rule with the same identifier already exists in the engine.
    DuplicateRuleId(String),
    /// No rule with the given identifier exists in the engine.
    UnknownRule(String),
    /// Adding the rule would exceed [`crate::MAX_RULES`].
    RuleLimitReached {
        /// Maximum number of rules one engine accepts.
        limit: usize,
    },
    /// A webhook sender or evaluation configuration value is invalid.
    InvalidConfig(String),
    /// Persisted engine state JSON was malformed.
    InvalidJson(String),
    /// Persisted engine state uses a schema version this build cannot load.
    UnsupportedSchemaVersion(u32),
    /// Persisted engine state is structurally valid JSON but failed semantic validation.
    InvalidState(String),
    /// Serializing engine state failed.
    Serialization(String),
}

impl fmt::Display for AlertError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRule(reason) => write!(formatter, "invalid alert rule: {reason}"),
            Self::DuplicateRuleId(id) => write!(formatter, "alert rule '{id}' already exists"),
            Self::UnknownRule(id) => write!(formatter, "alert rule '{id}' does not exist"),
            Self::RuleLimitReached { limit } => {
                write!(formatter, "alert rule limit of {limit} reached")
            }
            Self::InvalidConfig(reason) => {
                write!(formatter, "invalid webhook configuration: {reason}")
            }
            Self::InvalidJson(reason) => write!(formatter, "invalid alert state JSON: {reason}"),
            Self::UnsupportedSchemaVersion(version) => write!(
                formatter,
                "unsupported alert state schema version {version} (expected {})",
                crate::ALERT_STATE_SCHEMA_VERSION
            ),
            Self::InvalidState(reason) => write!(formatter, "invalid alert state: {reason}"),
            Self::Serialization(reason) => {
                write!(formatter, "could not serialize alert state: {reason}")
            }
        }
    }
}

impl std::error::Error for AlertError {}

/// Reason an IP address is rejected as a webhook target unless local endpoints are allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockedRange {
    /// Unspecified or "this network" addresses (`0.0.0.0/8`, `::`).
    Unspecified,
    /// Loopback addresses (`127.0.0.0/8`, `::1`).
    Loopback,
    /// Private-use IPv4 networks (`10/8`, `172.16/12`, `192.168/16`).
    Private,
    /// Shared address space / carrier-grade NAT (`100.64.0.0/10`).
    Shared,
    /// Link-local addresses (`169.254/16`, `fe80::/10`).
    LinkLocal,
    /// Documentation ranges (`192.0.2/24`, `198.51.100/24`, `203.0.113/24`, `2001:db8::/32`).
    Documentation,
    /// IPv6 unique-local addresses (`fc00::/7`).
    UniqueLocal,
    /// Multicast addresses (`224/4`, `ff00::/8`).
    Multicast,
    /// Limited IPv4 broadcast address (`255.255.255.255`).
    Broadcast,
    /// Reserved, benchmarking, IETF-protocol or otherwise non-public-unicast ranges.
    Reserved,
}

impl BlockedRange {
    /// Returns a short lowercase label suitable for logs and error messages.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unspecified => "unspecified",
            Self::Loopback => "loopback",
            Self::Private => "private",
            Self::Shared => "shared",
            Self::LinkLocal => "link-local",
            Self::Documentation => "documentation",
            Self::UniqueLocal => "unique-local",
            Self::Multicast => "multicast",
            Self::Broadcast => "broadcast",
            Self::Reserved => "reserved",
        }
    }
}

impl fmt::Display for BlockedRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why a webhook URL was rejected or could not be resolved.
///
/// Messages never echo the full URL (query strings may carry tokens) and never include secret
/// material; only the scheme or host name may appear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookUrlError {
    /// The URL string was empty.
    Empty,
    /// The URL was longer than [`crate::MAX_WEBHOOK_URL_LEN`] bytes.
    TooLong {
        /// Actual byte length.
        len: usize,
        /// Maximum accepted byte length.
        limit: usize,
    },
    /// Only `http` and `https` webhook URLs are accepted.
    UnsupportedScheme(String),
    /// The URL contained userinfo (`user@host`), which is never accepted for webhooks.
    UserInfo,
    /// The URL syntax was invalid; the payload is a bounded reason.
    InvalidUrl(String),
    /// The host name could not be resolved through the system resolver.
    ResolutionFailed {
        /// Host that failed to resolve.
        host: String,
    },
    /// Name resolution returned no addresses.
    NoAddresses {
        /// Host with no addresses.
        host: String,
    },
    /// The host resolved to an address in a blocked non-public range.
    BlockedAddress {
        /// Host name or IP literal from the URL.
        host: String,
        /// Blocked address that was resolved or parsed.
        address: IpAddr,
        /// Range the address belongs to.
        range: BlockedRange,
    },
}

impl fmt::Display for WebhookUrlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("webhook URL is empty"),
            Self::TooLong { len, limit } => {
                write!(formatter, "webhook URL is {len} bytes; limit is {limit}")
            }
            Self::UnsupportedScheme(scheme) => write!(
                formatter,
                "unsupported webhook URL scheme '{scheme}' (only http and https are allowed)"
            ),
            Self::UserInfo => formatter.write_str("webhook URL must not contain userinfo"),
            Self::InvalidUrl(reason) => write!(formatter, "invalid webhook URL: {reason}"),
            Self::ResolutionFailed { host } => {
                write!(formatter, "webhook host '{host}' could not be resolved")
            }
            Self::NoAddresses { host } => {
                write!(formatter, "webhook host '{host}' resolved to no addresses")
            }
            Self::BlockedAddress {
                host,
                address,
                range,
            } => write!(
                formatter,
                "webhook host '{host}' resolves to blocked {range} address {address}"
            ),
        }
    }
}

impl std::error::Error for WebhookUrlError {}

/// Reason webhook signature verification failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignatureError {
    /// The signature header was not `sha256=` followed by 64 hexadecimal characters.
    MalformedSignature,
    /// The timestamp header was missing or not a decimal integer.
    MalformedTimestamp,
    /// The timestamp was further than the accepted tolerance from the receiver's clock.
    StaleTimestamp,
    /// The signature did not match the HMAC-SHA-256 over timestamp bytes plus body bytes.
    Mismatch,
}

impl fmt::Display for SignatureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedSignature => {
                formatter.write_str("signature must be sha256=<64 hex characters>")
            }
            Self::MalformedTimestamp => formatter
                .write_str("timestamp header must be a decimal Unix epoch millisecond value"),
            Self::StaleTimestamp => {
                formatter.write_str("webhook timestamp is outside the accepted tolerance window")
            }
            Self::Mismatch => formatter.write_str("webhook signature does not match"),
        }
    }
}

impl std::error::Error for SignatureError {}
