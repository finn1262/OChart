use std::fmt;
use std::hash::{Hash, Hasher};

use crate::market::{Expiry, MarketType};
use crate::timeframe::Timeframe;

/// Canonical identity of one market series: venue, market type, symbol, expiry and timeframe.
///
/// Spot and perpetual contracts with the same ticker, and dated futures with distinct
/// expiries, are distinct keys: equality, hashing and [`Display`](fmt::Display) all include
/// the market identity so cache keys, streams, drawings and settings never collide.
///
/// [`SeriesKey::new`] preserves the legacy three-argument contract and defaults to
/// [`MarketType::Spot`] with no expiry. Use [`SeriesKey::for_market`] for explicit market
/// identity.
#[derive(Debug, Clone)]
pub struct SeriesKey {
    venue: String,
    market_type: MarketType,
    symbol: String,
    expiry: Option<Expiry>,
    timeframe: Timeframe,
    explicit_market: bool,
}

impl SeriesKey {
    /// Creates a validated legacy spot series key with no expiry.
    ///
    /// Venue and symbol must each be non-empty, at most 64 bytes, and contain no whitespace or
    /// control characters. Values are stored exactly as supplied; canonicalisation belongs to
    /// venue adapters. Legacy keys remain accepted by adapters whose canonical symbol mapping
    /// predates multi-market identity.
    pub fn new(
        venue: impl Into<String>,
        symbol: impl Into<String>,
        timeframe: Timeframe,
    ) -> Result<Self, SeriesKeyError> {
        Self::for_market(venue, MarketType::Spot, symbol, None, timeframe).map(|mut key| {
            key.explicit_market = false;
            key
        })
    }

    /// Creates a validated series key with explicit market type and optional settlement expiry.
    ///
    /// # Errors
    ///
    /// Returns an error under the same identifier rules as [`SeriesKey::new`].
    pub fn for_market(
        venue: impl Into<String>,
        market_type: MarketType,
        symbol: impl Into<String>,
        expiry: Option<Expiry>,
        timeframe: Timeframe,
    ) -> Result<Self, SeriesKeyError> {
        let venue = venue.into();
        let symbol = symbol.into();
        validate_identifier("venue", &venue)?;
        validate_identifier("symbol", &symbol)?;
        Ok(Self {
            venue,
            market_type,
            symbol,
            expiry,
            timeframe,
            explicit_market: true,
        })
    }

    /// Exchange or data-source identifier, for example "DEMO" or "BINANCE".
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Market type of this series (spot, perpetual or dated future).
    pub const fn market_type(&self) -> MarketType {
        self.market_type
    }

    /// Instrument identifier within the venue, for example "BTCUSD".
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// UTC settlement date of a dated futures contract, when applicable.
    pub const fn expiry(&self) -> Option<Expiry> {
        self.expiry
    }

    /// Timeframe of bars produced for this series.
    pub const fn timeframe(&self) -> Timeframe {
        self.timeframe
    }

    /// True when the key was built with [`SeriesKey::for_market`] rather than the legacy
    /// [`SeriesKey::new`] spot default.
    ///
    /// Adapters use this to honour legacy saved keys that predate market-type identity while
    /// enforcing strict identity checks for explicit keys.
    pub const fn has_explicit_market(&self) -> bool {
        self.explicit_market
    }
}

/// Identity comparison ignores `explicit_market`: a legacy spot key and an explicit spot key
/// for the same venue, symbol and timeframe are the same series.
impl PartialEq for SeriesKey {
    fn eq(&self, other: &Self) -> bool {
        self.venue == other.venue
            && self.market_type == other.market_type
            && self.symbol == other.symbol
            && self.expiry == other.expiry
            && self.timeframe == other.timeframe
    }
}

impl Eq for SeriesKey {}

impl Hash for SeriesKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (
            &self.venue,
            self.market_type,
            &self.symbol,
            self.expiry,
            self.timeframe,
        )
            .hash(state);
    }
}

impl fmt::Display for SeriesKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.market_type == MarketType::Spot {
            return write!(formatter, "{}:{}", self.venue, self.symbol);
        }
        write!(
            formatter,
            "{}:{}:{}",
            self.venue,
            self.symbol,
            self.market_type.id()
        )?;
        if let Some(expiry) = self.expiry {
            write!(formatter, ":{expiry}")?;
        }
        Ok(())
    }
}

fn validate_identifier(field: &'static str, value: &str) -> Result<(), SeriesKeyError> {
    const MAX_IDENTIFIER_LEN: usize = 64;
    if value.is_empty() {
        return Err(SeriesKeyError::Empty(field));
    }
    if value.len() > MAX_IDENTIFIER_LEN {
        return Err(SeriesKeyError::TooLong(field));
    }
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(SeriesKeyError::InvalidCharacter(field));
    }
    Ok(())
}

/// Error returned when a series identifier is not valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeriesKeyError {
    /// The named identifier was empty.
    Empty(&'static str),
    /// The named identifier was longer than 64 bytes.
    TooLong(&'static str),
    /// The named identifier contained whitespace or a control character.
    InvalidCharacter(&'static str),
}

impl fmt::Display for SeriesKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty(field) => write!(formatter, "invalid {field}: value must not be empty"),
            Self::TooLong(field) => {
                write!(formatter, "invalid {field}: value must be at most 64 bytes")
            }
            Self::InvalidCharacter(field) => {
                write!(
                    formatter,
                    "invalid {field}: whitespace and control characters are not allowed"
                )
            }
        }
    }
}

impl std::error::Error for SeriesKeyError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn valid_key_exposes_its_parts() {
        let key = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series key");
        assert_eq!(key.venue(), "DEMO");
        assert_eq!(key.symbol(), "BTCUSD");
        assert_eq!(key.market_type(), MarketType::Spot);
        assert_eq!(key.expiry(), None);
        assert!(!key.has_explicit_market());
        assert_eq!(key.timeframe(), Timeframe::M1);
        assert_eq!(key.to_string(), "DEMO:BTCUSD");
    }

    #[test]
    fn spot_and_perpetual_with_identical_symbol_are_distinct() {
        let spot = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("spot");
        let perp = SeriesKey::for_market(
            "BINANCE",
            MarketType::Perpetual,
            "BTCUSDT",
            None,
            Timeframe::M1,
        )
        .expect("perp");
        assert_ne!(spot, perp);
        assert_ne!(spot.to_string(), perp.to_string());
        assert_eq!(spot.to_string(), "BINANCE:BTCUSDT");
        assert_eq!(perp.to_string(), "BINANCE:BTCUSDT:perp");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.expiry(), None);
        assert!(perp.has_explicit_market());
        let mut keys = HashSet::new();
        assert!(keys.insert(spot.clone()));
        assert!(keys.insert(perp));
        assert_eq!(keys.len(), 2);
    }

    #[test]
    fn dated_futures_with_distinct_expiries_are_distinct() {
        let march = Expiry::parse("2026-03-27").expect("march expiry");
        let june = Expiry::parse("2026-06-26").expect("june expiry");
        let first = SeriesKey::for_market(
            "DERIBIT",
            MarketType::Future,
            "BTC-27MAR26",
            Some(march),
            Timeframe::M1,
        )
        .expect("march future");
        let second = SeriesKey::for_market(
            "DERIBIT",
            MarketType::Future,
            "BTC-27MAR26",
            Some(june),
            Timeframe::M1,
        )
        .expect("june future");
        assert_ne!(first, second);
        assert_eq!(first.expiry(), Some(march));
        assert_eq!(first.to_string(), "DERIBIT:BTC-27MAR26:future:2026-03-27");
        assert_eq!(second.to_string(), "DERIBIT:BTC-27MAR26:future:2026-06-26");
    }

    #[test]
    fn explicit_spot_matches_legacy_spot_key() {
        let legacy = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M5).expect("legacy");
        let explicit =
            SeriesKey::for_market("BINANCE", MarketType::Spot, "BTCUSDT", None, Timeframe::M5)
                .expect("explicit");
        assert_eq!(legacy, explicit);
        assert_eq!(legacy.to_string(), explicit.to_string());
    }

    #[test]
    fn empty_identifiers_are_rejected() {
        assert_eq!(
            SeriesKey::new("", "BTCUSD", Timeframe::M1),
            Err(SeriesKeyError::Empty("venue"))
        );
        assert_eq!(
            SeriesKey::new("DEMO", "", Timeframe::M1),
            Err(SeriesKeyError::Empty("symbol"))
        );
        assert_eq!(
            SeriesKey::for_market("", MarketType::Perpetual, "BTCUSDT", None, Timeframe::M1),
            Err(SeriesKeyError::Empty("venue"))
        );
    }

    #[test]
    fn whitespace_control_and_overlong_identifiers_are_rejected() {
        assert_eq!(
            SeriesKey::new("DE MO", "BTCUSD", Timeframe::M1),
            Err(SeriesKeyError::InvalidCharacter("venue"))
        );
        assert_eq!(
            SeriesKey::new("DEMO", "BTC\nUSD", Timeframe::M1),
            Err(SeriesKeyError::InvalidCharacter("symbol"))
        );
        let long = "A".repeat(65);
        assert_eq!(
            SeriesKey::new(long, "BTCUSD", Timeframe::M1),
            Err(SeriesKeyError::TooLong("venue"))
        );
    }
}
