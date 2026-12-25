use std::fmt;

use crate::timeframe::Timeframe;

/// Canonical identity of one market series: venue, symbol and timeframe.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SeriesKey {
    venue: String,
    symbol: String,
    timeframe: Timeframe,
}

impl SeriesKey {
    /// Creates a validated series key.
    ///
    /// Venue and symbol must each be non-empty, at most 64 bytes, and contain no whitespace or
    /// control characters. Values are stored exactly as supplied; canonicalisation belongs to
    /// venue adapters.
    pub fn new(
        venue: impl Into<String>,
        symbol: impl Into<String>,
        timeframe: Timeframe,
    ) -> Result<Self, SeriesKeyError> {
        let venue = venue.into();
        let symbol = symbol.into();
        validate_identifier("venue", &venue)?;
        validate_identifier("symbol", &symbol)?;
        Ok(Self {
            venue,
            symbol,
            timeframe,
        })
    }

    /// Exchange or data-source identifier, for example "DEMO" or "BINANCE".
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Instrument identifier within the venue, for example "BTCUSD".
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Timeframe of bars produced for this series.
    pub const fn timeframe(&self) -> Timeframe {
        self.timeframe
    }
}

impl fmt::Display for SeriesKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.venue, self.symbol)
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

    #[test]
    fn valid_key_exposes_its_parts() {
        let key = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series key");
        assert_eq!(key.venue(), "DEMO");
        assert_eq!(key.symbol(), "BTCUSD");
        assert_eq!(key.timeframe(), Timeframe::M1);
        assert_eq!(key.to_string(), "DEMO:BTCUSD");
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
