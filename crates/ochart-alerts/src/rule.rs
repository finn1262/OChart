//! Alert rule vocabulary: series identity, direction, crossing condition, mode and policy.
//!
//! Rules are plain serde types so the application can build, edit and persist them. Every rule
//! stores a plain [`AlertSeriesKey`] (venue, symbol, timeframe code strings) instead of
//! `ochart_core::SeriesKey` because core keys are intentionally not serde-enabled; conversions
//! validate and produce a canonical [`SeriesKey`] when needed.

use std::fmt;
use std::str::FromStr;

use ochart_core::{Expiry, MarketType, SeriesKey, Timeframe};
use serde::{Deserialize, Serialize};

use crate::error::AlertError;

use crate::ssrf::MAX_WEBHOOK_URL_LEN;

/// Maximum length in bytes of a rule identifier.
pub const MAX_RULE_ID_LEN: usize = 64;
/// Maximum length in bytes of a webhook secret identifier.
pub const MAX_SECRET_ID_LEN: usize = 128;

/// Series identity stored in alert rules, events, logs and persisted state.
///
/// The fields mirror [`ochart_core::SeriesKey`] as strings so the type is serde-friendly. Use
/// [`AlertSeriesKey::new`] or [`AlertSeriesKey::from_series_key`] to build valid values and
/// [`AlertSeriesKey::to_series_key`] to convert back.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertSeriesKey {
    /// Exchange or data-source identifier, for example `DEMO` or `BINANCE`.
    pub venue: String,
    /// Instrument identifier within the venue, for example `BTCUSDT`.
    pub symbol: String,
    /// Canonical timeframe code: `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d` or `1w`.
    pub timeframe: String,
    /// Stable market type id (`spot`, `perp`, `future`); empty or missing means Spot.
    pub market_type: String,
    /// UTC settlement date (`YYYY-MM-DD`) of a dated futures contract, when applicable.
    pub expiry: Option<String>,
}

impl Default for AlertSeriesKey {
    fn default() -> Self {
        Self {
            venue: String::new(),
            symbol: String::new(),
            timeframe: String::new(),
            market_type: MarketType::Spot.id().to_owned(),
            expiry: None,
        }
    }
}

impl AlertSeriesKey {
    /// Creates a validated spot series key from plain strings.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when venue or symbol are empty, too long or contain
    /// whitespace/control characters, or when the timeframe is not a supported code.
    pub fn new(
        venue: impl Into<String>,
        symbol: impl Into<String>,
        timeframe: impl Into<String>,
    ) -> Result<Self, AlertError> {
        let key = Self {
            venue: venue.into(),
            symbol: symbol.into(),
            timeframe: timeframe.into(),
            market_type: MarketType::Spot.id().to_owned(),
            expiry: None,
        };
        key.validate()?;
        Ok(key)
    }

    /// Converts a canonical core series key into the serializable alert form.
    pub fn from_series_key(key: &SeriesKey) -> Self {
        Self {
            venue: key.venue().to_owned(),
            symbol: key.symbol().to_owned(),
            timeframe: key.timeframe().code().to_owned(),
            market_type: key.market_type().id().to_owned(),
            expiry: key.expiry().map(|expiry| expiry.to_string()),
        }
    }

    /// Parsed market type; an empty legacy field means Spot.
    pub fn parsed_market_type(&self) -> Result<MarketType, AlertError> {
        match self.market_type.as_str() {
            "" => Ok(MarketType::Spot),
            id => MarketType::from_id(id)
                .ok_or_else(|| AlertError::InvalidRule(format!("market type: unknown '{id}'"))),
        }
    }

    /// Parsed UTC settlement expiry, when present.
    pub fn parsed_expiry(&self) -> Result<Option<Expiry>, AlertError> {
        match self.expiry.as_deref() {
            None | Some("") => Ok(None),
            Some(raw) => Expiry::parse(raw)
                .map(Some)
                .map_err(|error| AlertError::InvalidRule(format!("expiry: {error}"))),
        }
    }

    /// Parses the stored timeframe code.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when the code is not a supported timeframe.
    pub fn parsed_timeframe(&self) -> Result<Timeframe, AlertError> {
        Timeframe::from_str(&self.timeframe)
            .map_err(|error| AlertError::InvalidRule(format!("series: {error}")))
    }

    /// Validates the stored strings.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] with a reason when any component is invalid.
    pub fn validate(&self) -> Result<(), AlertError> {
        self.to_series_key().map(|_| ())
    }

    /// Converts the stored key back into a validated [`SeriesKey`].
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when any component is invalid.
    pub fn to_series_key(&self) -> Result<SeriesKey, AlertError> {
        let timeframe = self.parsed_timeframe()?;
        SeriesKey::for_market(
            self.venue.clone(),
            self.parsed_market_type()?,
            self.symbol.clone(),
            self.parsed_expiry()?,
            timeframe,
        )
        .map_err(|error| AlertError::InvalidRule(format!("series: {error}")))
    }

    /// Returns the nominal duration of one bar of this series in milliseconds.
    ///
    /// Returns `Ok(None)` for tick timeframes (\`1T\`, \`10T\`, custom \\`<N>T\\`), which have
    /// no fixed time duration; alert evaluation treats every closed tick bar as consecutive.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when the timeframe code is invalid.
    pub fn timeframe_duration_ms(&self) -> Result<Option<i64>, AlertError> {
        Ok(self.parsed_timeframe()?.duration_ms())
    }

    /// Returns `true` when this key identifies the same series as a canonical [`SeriesKey`].
    pub fn matches_series(&self, key: &SeriesKey) -> bool {
        self.parsed_market_type().ok() == Some(key.market_type())
            && self.parsed_expiry().ok().flatten() == key.expiry()
            && self.venue == key.venue()
            && self.symbol == key.symbol()
            && self.timeframe == key.timeframe().code()
    }
}

impl fmt::Display for AlertSeriesKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let market = self.parsed_market_type().unwrap_or_default();
        if market == MarketType::Spot {
            return write!(
                formatter,
                "{}:{} [{}]",
                self.venue, self.symbol, self.timeframe
            );
        }
        match self.expiry.as_deref() {
            Some(expiry) if !expiry.is_empty() => write!(
                formatter,
                "{}:{} {} {} [{}]",
                self.venue,
                self.symbol,
                market.label(),
                expiry,
                self.timeframe
            ),
            _ => write!(
                formatter,
                "{}:{} {} [{}]",
                self.venue,
                self.symbol,
                market.label(),
                self.timeframe
            ),
        }
    }
}

/// Direction of price movement that can trigger a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertDirection {
    /// Only upward crossings of the level trigger.
    Above,
    /// Only downward crossings of the level trigger.
    Below,
    /// Crossings in either direction trigger.
    Both,
}

const ABOVE_CONDITIONS: [AlertCondition; 1] = [AlertCondition::CrossAbove];
const BELOW_CONDITIONS: [AlertCondition; 1] = [AlertCondition::CrossBelow];
const BOTH_CONDITIONS: [AlertCondition; 2] =
    [AlertCondition::CrossAbove, AlertCondition::CrossBelow];

impl AlertDirection {
    /// Returns the specific crossing conditions this direction evaluates, in deterministic order.
    pub const fn conditions(self) -> &'static [AlertCondition] {
        match self {
            Self::Above => &ABOVE_CONDITIONS,
            Self::Below => &BELOW_CONDITIONS,
            Self::Both => &BOTH_CONDITIONS,
        }
    }

    /// Returns `true` when `condition` belongs to this direction.
    pub const fn includes(self, condition: AlertCondition) -> bool {
        matches!(
            (self, condition),
            (Self::Above, AlertCondition::CrossAbove)
                | (Self::Below, AlertCondition::CrossBelow)
                | (
                    Self::Both,
                    AlertCondition::CrossAbove | AlertCondition::CrossBelow
                )
        )
    }

    /// Returns the lowercase label used in messages and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
            Self::Both => "both",
        }
    }
}

impl fmt::Display for AlertDirection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A specific bar-close crossing condition. This is the condition component of the dedupe key
/// (rule id + bar time + condition) and of the alert log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertCondition {
    /// Close moved from at or below the level to strictly above it.
    CrossAbove,
    /// Close moved from at or above the level to strictly below it.
    CrossBelow,
}

impl AlertCondition {
    /// Returns the snake_case condition label also used in JSON.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CrossAbove => "cross_above",
            Self::CrossBelow => "cross_below",
        }
    }

    /// Returns the human-readable crossing verb used in alert messages.
    pub const fn verb(self) -> &'static str {
        match self {
            Self::CrossAbove => "above",
            Self::CrossBelow => "below",
        }
    }

    /// Returns the direction that contains this single crossing condition.
    pub const fn direction(self) -> AlertDirection {
        match self {
            Self::CrossAbove => AlertDirection::Above,
            Self::CrossBelow => AlertDirection::Below,
        }
    }
}

impl fmt::Display for AlertCondition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How often a rule may trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertMode {
    /// Trigger at most once until [`crate::AlertEngine::rearm_rule`] explicitly re-arms the rule.
    Once,
    /// Trigger on every eligible crossing.
    EveryCrossing,
}

/// What happens when closed bars are missing between the last evaluated bar and the new bar.
///
/// A gap is detected when the new closed bar's open time is more than one timeframe interval after
/// the last evaluated bar's open time, for example after the application was offline or a feed was
/// disconnected while bars kept closing at the venue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedPolicy {
    /// Skip evaluation across the gap: advance the baseline to the new bar and log
    /// [`crate::AlertLogKind::MissedOffline`] without triggering, even if the closes differ across
    /// the level. This avoids stale alerts for crossings that may have happened while offline.
    IgnoreMissed,
    /// Evaluate across the gap using the last known close as the previous close and the new bar's
    /// close as the current close. A crossing found this way triggers normally; missed bars are
    /// never synthesized or replayed.
    EvaluateMissed,
}

/// Returns the crossing condition produced by moving from `previous_close` to `close` at `level`.
///
/// - Above: `previous_close <= level && close > level`.
/// - Below: `previous_close >= level && close < level`.
///
/// Equality with the level never triggers by itself: a bar that merely touches the level has a
/// close equal to `level`, which satisfies neither strict inequality. Closed bars are unique, so
/// gaps are handled from the closes on either side of the gap.
#[must_use]
pub fn crossing_condition(previous_close: f64, close: f64, level: f64) -> Option<AlertCondition> {
    if previous_close <= level && close > level {
        Some(AlertCondition::CrossAbove)
    } else if previous_close >= level && close < level {
        Some(AlertCondition::CrossBelow)
    } else {
        None
    }
}

/// A bar-close price alert rule.
///
/// Rules never evaluate forming bars: [`crate::AlertEngine::evaluate_closed`] only accepts a
/// validated [`ochart_core::ClosedBar`]. Webhook secrets are never stored on a rule; only the
/// optional endpoint URL and an opaque secret identifier resolved through
/// [`crate::SecretStore`] at delivery time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlertRule {
    /// Unique rule identifier (1-64 bytes, first character ASCII alphanumeric, then ASCII
    /// alphanumeric or `- _ . :`).
    pub id: String,
    /// Series this rule evaluates.
    pub series: AlertSeriesKey,
    /// Trigger price level; must be finite.
    pub level: f64,
    /// Crossing directions evaluated.
    pub direction: AlertDirection,
    /// Once or every crossing.
    pub mode: AlertMode,
    /// Whether the rule is enabled. Disabled rules never trigger, but keep their baseline warm
    /// and record [`crate::AlertLogKind::Disabled`] when a crossing is observed.
    pub enabled: bool,
    /// Whether the application should play a sound when this rule triggers.
    pub sound: bool,
    /// Optional webhook endpoint URL (http or https).
    pub webhook_url: Option<String>,
    /// Secret identifier passed to [`crate::SecretStore::get_secret`] when signing webhooks.
    /// Required when `webhook_url` is set.
    pub webhook_secret_id: Option<String>,
    /// Behavior for gaps between evaluated closed bars.
    pub missed_policy: MissedPolicy,
    /// UTC epoch milliseconds when the rule was created.
    pub created_ms: i64,
}

impl AlertRule {
    /// Creates an enabled, repeating rule with sound on, no webhook and `IgnoreMissed` policy.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when the id, series or level is invalid.
    pub fn new(
        id: impl Into<String>,
        series: AlertSeriesKey,
        level: f64,
        direction: AlertDirection,
    ) -> Result<Self, AlertError> {
        let rule = Self {
            id: id.into(),
            series,
            level,
            direction,
            mode: AlertMode::EveryCrossing,
            enabled: true,
            sound: true,
            webhook_url: None,
            webhook_secret_id: None,
            missed_policy: MissedPolicy::IgnoreMissed,
            created_ms: 0,
        };
        rule.validate()?;
        Ok(rule)
    }

    /// Sets the trigger mode.
    #[must_use]
    pub fn with_mode(mut self, mode: AlertMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets whether the rule is enabled.
    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets whether the application should play a sound on trigger.
    #[must_use]
    pub fn with_sound(mut self, sound: bool) -> Self {
        self.sound = sound;
        self
    }

    /// Sets the missed-bar policy.
    #[must_use]
    pub fn with_missed_policy(mut self, missed_policy: MissedPolicy) -> Self {
        self.missed_policy = missed_policy;
        self
    }

    /// Sets the creation timestamp in UTC epoch milliseconds.
    #[must_use]
    pub fn with_created_ms(mut self, created_ms: i64) -> Self {
        self.created_ms = created_ms;
        self
    }

    /// Configures signed webhook delivery to `url` using the secret stored under `secret_id`.
    ///
    /// Builder values are validated by [`AlertRule::validate`] (called by
    /// [`crate::AlertEngine::add_rule`]); an empty URL, empty secret id or mismatched pair is
    /// rejected there.
    #[must_use]
    pub fn with_webhook(mut self, url: impl Into<String>, secret_id: impl Into<String>) -> Self {
        self.webhook_url = Some(url.into());
        self.webhook_secret_id = Some(secret_id.into());
        self
    }

    /// Removes any webhook configuration from the rule.
    #[must_use]
    pub fn without_webhook(mut self) -> Self {
        self.webhook_url = None;
        self.webhook_secret_id = None;
        self
    }

    /// Validates every field of the rule.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] describing the first invalid field. Error messages
    /// never echo the webhook URL or secret identifier.
    pub fn validate(&self) -> Result<(), AlertError> {
        if !is_valid_rule_id(&self.id) {
            return Err(AlertError::InvalidRule(format!(
                "rule id must be 1-{MAX_RULE_ID_LEN} bytes, start with an ASCII alphanumeric character and contain only ASCII alphanumeric characters or '-', '_', '.', ':'"
            )));
        }
        self.series.validate()?;
        if !self.level.is_finite() {
            return Err(AlertError::InvalidRule(
                "trigger level must be finite".to_owned(),
            ));
        }
        match (&self.webhook_url, &self.webhook_secret_id) {
            (None, None) => {}
            (Some(url), Some(secret_id)) => {
                if url.is_empty() || url.len() > MAX_WEBHOOK_URL_LEN {
                    return Err(AlertError::InvalidRule(format!(
                        "webhook URL must be 1-{MAX_WEBHOOK_URL_LEN} bytes"
                    )));
                }
                if url
                    .chars()
                    .any(|character| character.is_control() || character.is_whitespace())
                {
                    return Err(AlertError::InvalidRule(
                        "webhook URL must not contain whitespace or control characters".to_owned(),
                    ));
                }
                if secret_id.is_empty() || secret_id.len() > MAX_SECRET_ID_LEN {
                    return Err(AlertError::InvalidRule(format!(
                        "webhook secret id must be 1-{MAX_SECRET_ID_LEN} bytes"
                    )));
                }
                if secret_id.chars().any(char::is_control) {
                    return Err(AlertError::InvalidRule(
                        "webhook secret id must not contain control characters".to_owned(),
                    ));
                }
            }
            (Some(_), None) => {
                return Err(AlertError::InvalidRule(
                    "webhook URL requires a webhook secret id".to_owned(),
                ));
            }
            (None, Some(_)) => {
                return Err(AlertError::InvalidRule(
                    "webhook secret id requires a webhook URL".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

/// Returns `true` when `value` is a valid alert rule identifier.
///
/// Rule ids follow the workspace identifier rules: 1-64 bytes, first character ASCII
/// alphanumeric, remaining characters ASCII alphanumeric or `- _ . :`.
#[must_use]
pub fn is_valid_rule_id(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_RULE_ID_LEN {
        return false;
    }
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | ':')
        })
}

#[cfg(test)]
mod market_identity_tests {
    use super::*;

    #[test]
    fn legacy_alert_series_json_defaults_to_spot() {
        let legacy = r#"{"venue":"BINANCE","symbol":"BTCUSDT","timeframe":"1m"}"#;
        let key: AlertSeriesKey = serde_json::from_str(legacy).expect("legacy alert key");
        assert_eq!(key.market_type, "spot");
        assert_eq!(key.expiry, None);
        assert_eq!(key.parsed_market_type().expect("market"), MarketType::Spot);
        assert_eq!(
            key.to_series_key().expect("series"),
            SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("key")
        );
    }

    #[test]
    fn spot_perp_and_dated_future_alert_keys_are_distinct() {
        let spot = AlertSeriesKey::from_series_key(
            &SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("spot"),
        );
        let perp = AlertSeriesKey::from_series_key(
            &SeriesKey::for_market(
                "BINANCE",
                MarketType::Perpetual,
                "BTCUSDT",
                None,
                Timeframe::M1,
            )
            .expect("perp"),
        );
        let expiry = Expiry::parse("2027-03-26").expect("expiry");
        let future = AlertSeriesKey::from_series_key(
            &SeriesKey::for_market(
                "BINANCE",
                MarketType::Future,
                "BTCUSDT_270326",
                Some(expiry),
                Timeframe::M1,
            )
            .expect("future"),
        );
        assert_ne!(spot, perp);
        assert_ne!(perp, future);
        assert!(spot.to_string().contains("BINANCE:BTCUSDT [1m]"));
        assert!(perp.to_string().contains("Perp"));
        assert!(future.to_string().contains("2027-03-26"));
        for key in [&spot, &perp, &future] {
            let series = key.to_series_key().expect("roundtrip");
            assert!(key.matches_series(&series));
        }
    }
}
