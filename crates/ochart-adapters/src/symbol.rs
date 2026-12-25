//! Canonical symbol mapping between OChart series keys and venue instruments.

use std::fmt;

use ochart_core::{SeriesKey, Timeframe};
use ochart_sdk::AdapterError;

const MAX_SYMBOL_LEN: usize = 64;

/// A symbol recognised by a venue adapter.
///
/// The canonical symbol is the OChart SeriesKey symbol. Venue identifiers that differ
/// (for example Kraken REST pairs versus WebSocket symbols) stay inside the adapter; this
/// type exposes the venue-native identifier for logging and request construction.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalSymbol {
    venue: String,
    symbol: String,
    venue_symbol: String,
    display_name: String,
    base: String,
    quote: String,
}

impl CanonicalSymbol {
    /// Creates a validated canonical symbol.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when a required identifier is empty, too long or contains
    /// whitespace or control characters.
    pub fn new(
        venue: impl Into<String>,
        symbol: impl Into<String>,
        venue_symbol: impl Into<String>,
        display_name: impl Into<String>,
        base: impl Into<String>,
        quote: impl Into<String>,
    ) -> Result<Self, AdapterError> {
        let candidate = Self {
            venue: venue.into(),
            symbol: symbol.into(),
            venue_symbol: venue_symbol.into(),
            display_name: display_name.into(),
            base: base.into(),
            quote: quote.into(),
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub(crate) fn builtin(
        venue: &str,
        symbol: &str,
        venue_symbol: &str,
        display_name: &str,
        base: &str,
        quote: &str,
    ) -> Self {
        let candidate = Self {
            venue: venue.to_owned(),
            symbol: symbol.to_owned(),
            venue_symbol: venue_symbol.to_owned(),
            display_name: display_name.to_owned(),
            base: base.to_owned(),
            quote: quote.to_owned(),
        };
        debug_assert!(candidate.validate().is_ok());
        candidate
    }

    fn validate(&self) -> Result<(), AdapterError> {
        for (field, value) in [
            ("venue", self.venue.as_str()),
            ("symbol", self.symbol.as_str()),
            ("venue symbol", self.venue_symbol.as_str()),
            ("display name", self.display_name.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(AdapterError::new(format!(
                    "symbol {field} must not be empty"
                )));
            }
        }
        if self.symbol.len() > MAX_SYMBOL_LEN || self.venue_symbol.len() > MAX_SYMBOL_LEN {
            return Err(AdapterError::new(
                "symbol identifiers must be at most 64 bytes",
            ));
        }
        for (field, value) in [
            ("symbol", self.symbol.as_str()),
            ("venue symbol", self.venue_symbol.as_str()),
            ("base", self.base.as_str()),
            ("quote", self.quote.as_str()),
        ] {
            if value
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
            {
                return Err(AdapterError::new(format!(
                    "symbol {field} contains whitespace or control characters"
                )));
            }
        }
        Ok(())
    }

    /// Canonical venue code, for example "BINANCE".
    pub fn venue(&self) -> &str {
        &self.venue
    }

    /// Canonical symbol used in SeriesKey, for example "BTCUSDT" or "BTC-USD".
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Venue-native identifier used in API paths and subscription payloads.
    pub fn venue_symbol(&self) -> &str {
        &self.venue_symbol
    }

    /// Human-readable pair label, for example "BTC/USDT".
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Base asset code when known (empty for some generic venue instruments).
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Quote asset code when known (empty for some generic venue instruments).
    pub fn quote(&self) -> &str {
        &self.quote
    }

    /// VENUE:SYMBOL label shown in the UI.
    pub fn label(&self) -> String {
        format!("{}:{}", self.venue, self.symbol)
    }

    /// Builds a SeriesKey for this symbol and timeframe.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when the series key fails validation.
    pub fn series_key(&self, timeframe: Timeframe) -> Result<SeriesKey, AdapterError> {
        SeriesKey::new(self.venue.clone(), self.symbol.clone(), timeframe)
            .map_err(|error| AdapterError::new(format!("invalid series key: {error}")))
    }
}

impl fmt::Display for CanonicalSymbol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.venue, self.symbol)
    }
}

/// Normalises user input for symbol lookup: trimmed, uppercase, with '/' and '-' removed.
pub(crate) fn compact_key(input: &str) -> String {
    input
        .trim()
        .chars()
        .filter(|character| !matches!(character, '/' | '-' | '_'))
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Returns true when input is acceptable as a raw identifier before venue validation.
pub(crate) fn has_valid_identifier_characters(input: &str, extra: &[char]) -> bool {
    !input.is_empty()
        && input.len() <= MAX_SYMBOL_LEN
        && input
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || extra.contains(&character))
}

/// Builds default symbols from a static table of
/// (symbol, venue_symbol, display_name, base, quote).
pub(crate) fn default_symbols_from_table(
    venue: &str,
    table: &[(&str, &str, &str, &str, &str)],
) -> Vec<CanonicalSymbol> {
    table
        .iter()
        .map(|(symbol, venue_symbol, display, base, quote)| {
            CanonicalSymbol::builtin(venue, symbol, venue_symbol, display, base, quote)
        })
        .collect()
}

/// Finds a default symbol matching input case-insensitively on symbol, venue symbol,
/// display name or compacted form (separators stripped).
pub(crate) fn find_default_symbol(
    venue: &str,
    table: &[(&str, &str, &str, &str, &str)],
    input: &str,
) -> Option<CanonicalSymbol> {
    let compact = compact_key(input);
    if compact.is_empty() {
        return None;
    }
    table
        .iter()
        .find(|(symbol, venue_symbol, display, _, _)| {
            compact_key(symbol) == compact
                || compact_key(venue_symbol) == compact
                || compact_key(display) == compact
        })
        .map(|(symbol, venue_symbol, display, base, quote)| {
            CanonicalSymbol::builtin(venue, symbol, venue_symbol, display, base, quote)
        })
}

/// Splits a compact quote-suffixed symbol (for example PEPEUSDT) using known quote assets.
pub(crate) fn split_quote_suffix(symbol: &str, quotes: &[&str]) -> Option<(String, String)> {
    for quote in quotes {
        if symbol.len() > quote.len() && symbol.ends_with(quote) {
            let base = &symbol[..symbol.len() - quote.len()];
            if !base.is_empty() {
                return Some((base.to_owned(), (*quote).to_owned()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_symbol_validates_and_exposes_fields() {
        let symbol =
            CanonicalSymbol::new("BINANCE", "BTCUSDT", "BTCUSDT", "BTC/USDT", "BTC", "USDT")
                .expect("valid symbol");
        assert_eq!(symbol.venue(), "BINANCE");
        assert_eq!(symbol.symbol(), "BTCUSDT");
        assert_eq!(symbol.venue_symbol(), "BTCUSDT");
        assert_eq!(symbol.display_name(), "BTC/USDT");
        assert_eq!(symbol.base(), "BTC");
        assert_eq!(symbol.quote(), "USDT");
        assert_eq!(symbol.label(), "BINANCE:BTCUSDT");
        assert_eq!(symbol.to_string(), "BINANCE:BTCUSDT");
        let key = symbol.series_key(Timeframe::H1).expect("series key");
        assert_eq!(key.venue(), "BINANCE");
        assert_eq!(key.symbol(), "BTCUSDT");
        assert_eq!(key.timeframe(), Timeframe::H1);

        assert!(CanonicalSymbol::new("", "BTC", "BTC", "BTC", "", "").is_err());
        assert!(CanonicalSymbol::new("V", "BTC USD", "BTC", "BTC", "", "").is_err());
        assert!(CanonicalSymbol::new("V", "BTC", "BTC\n", "BTC", "", "").is_err());
        assert!(CanonicalSymbol::new("V", "A".repeat(65), "BTC", "BTC", "", "").is_err());
        assert!(CanonicalSymbol::new("V", "BTC", "BTC", " ", "", "").is_err());
    }

    #[test]
    fn default_table_matching_handles_separators_and_case() {
        let table = [
            ("BTC-USDT", "BTC-USDT", "BTC/USDT", "BTC", "USDT"),
            ("ETH-USDT", "ETH-USDT", "ETH/USDT", "ETH", "USDT"),
        ];
        for input in ["BTC-USDT", "btc-usdt", "BTCUSDT", "btc/usdt", " BTC/USDT "] {
            let found = find_default_symbol("OKX", &table, input).expect("match");
            assert_eq!(found.symbol(), "BTC-USDT", "input {input}");
            assert_eq!(found.venue(), "OKX");
            assert_eq!(found.display_name(), "BTC/USDT");
        }
        assert!(find_default_symbol("OKX", &table, "").is_none());
        assert!(find_default_symbol("OKX", &table, "SOL-USDT").is_none());
        assert!(find_default_symbol("OKX", &table, "///").is_none());

        let defaults = default_symbols_from_table("OKX", &table);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0].symbol(), "BTC-USDT");
        assert_eq!(defaults[1].display_name(), "ETH/USDT");
    }

    #[test]
    fn quote_suffix_splitting_prefers_longest_match() {
        let quotes = ["USDT", "USDC", "USD", "BTC"];
        assert_eq!(
            split_quote_suffix("PEPEUSDT", &quotes),
            Some(("PEPE".to_owned(), "USDT".to_owned()))
        );
        assert_eq!(
            split_quote_suffix("BTCUSD", &quotes),
            Some(("BTC".to_owned(), "USD".to_owned()))
        );
        assert_eq!(
            split_quote_suffix("ETHBTC", &quotes),
            Some(("ETH".to_owned(), "BTC".to_owned()))
        );
        assert_eq!(split_quote_suffix("USDT", &quotes), None);
        assert_eq!(split_quote_suffix("PEPE", &quotes), None);
        assert_eq!(split_quote_suffix("PEPEXXX", &quotes), None);
    }

    #[test]
    fn compact_key_and_identifier_characters() {
        assert_eq!(compact_key(" btc/usdt "), "BTCUSDT");
        assert_eq!(compact_key("BTC-PERPETUAL"), "BTCPERPETUAL");
        assert!(has_valid_identifier_characters("BTC-USD", &['-']));
        assert!(!has_valid_identifier_characters("BTC USD", &['-']));
        assert!(!has_valid_identifier_characters("", &['-']));
        assert!(!has_valid_identifier_characters("BTC$USD", &['-']));
    }
}
