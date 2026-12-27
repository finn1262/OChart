//! Validated raw trade ticks used to build tick bars.

use std::fmt;

use crate::bar::Time;

/// Aggressor side of a trade, when the venue reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TradeSide {
    /// Buyer-initiated trade (aggressor bought at the ask).
    Buy,
    /// Seller-initiated trade (aggressor sold at the bid).
    Sell,
}

/// Error returned when raw trade values cannot form a valid trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeError {
    /// The named numeric field was NaN or infinite.
    NonFinite(&'static str),
    /// Price or quantity was zero or negative.
    NonPositive(&'static str),
    /// The optional trade identifier was empty after trimming, too long or contained control
    /// characters.
    InvalidId,
}

impl fmt::Display for TradeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite(field) => write!(formatter, "{field} must be finite"),
            Self::NonPositive(field) => write!(formatter, "{field} must be positive"),
            Self::InvalidId => formatter.write_str("trade id must be 1..=128 printable characters"),
        }
    }
}

impl std::error::Error for TradeError {}

/// One validated raw trade tick: UTC epoch milliseconds, positive finite price and quantity,
/// optional aggressor side and optional venue trade identifier.
#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    time: Time,
    price: f64,
    quantity: f64,
    side: Option<TradeSide>,
    id: Option<String>,
}

impl Trade {
    /// Maximum accepted trade identifier length in bytes.
    pub const MAX_ID_BYTES: usize = 128;

    /// Creates a validated trade.
    ///
    /// `price` and `quantity` must be finite and strictly positive. An identifier is trimmed;
    /// an empty identifier becomes `None`, while identifiers longer than
    /// [`Trade::MAX_ID_BYTES`] or containing control characters are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`TradeError`] for non-finite or non-positive numbers or an invalid id.
    pub fn new(
        time: Time,
        price: f64,
        quantity: f64,
        side: Option<TradeSide>,
        id: Option<impl Into<String>>,
    ) -> Result<Self, TradeError> {
        if !price.is_finite() {
            return Err(TradeError::NonFinite("price"));
        }
        if !quantity.is_finite() {
            return Err(TradeError::NonFinite("quantity"));
        }
        if price <= 0.0 {
            return Err(TradeError::NonPositive("price"));
        }
        if quantity <= 0.0 {
            return Err(TradeError::NonPositive("quantity"));
        }
        let id = match id {
            None => None,
            Some(raw) => {
                let text = raw.into();
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.len() > Self::MAX_ID_BYTES
                    || trimmed.chars().any(char::is_control)
                {
                    return Err(TradeError::InvalidId);
                } else {
                    Some(trimmed.to_owned())
                }
            }
        };
        Ok(Self {
            time,
            price,
            quantity,
            side,
            id,
        })
    }

    /// Trade time in UTC epoch milliseconds (venue trade timestamp).
    pub const fn time(&self) -> Time {
        self.time
    }

    /// Executed price.
    pub const fn price(&self) -> f64 {
        self.price
    }

    /// Executed quantity/base volume.
    pub const fn quantity(&self) -> f64 {
        self.quantity
    }

    /// Aggressor side when reported by the venue.
    pub const fn side(&self) -> Option<TradeSide> {
        self.side
    }

    /// Venue trade identifier when reported.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_trade_exposes_fields_and_trims_optional_id() {
        let trade = Trade::new(
            1_767_225_600_123,
            109.5,
            0.25,
            Some(TradeSide::Buy),
            Some("  42 "),
        )
        .expect("valid trade");
        assert_eq!(trade.time(), 1_767_225_600_123);
        assert_eq!(trade.price(), 109.5);
        assert_eq!(trade.quantity(), 0.25);
        assert_eq!(trade.side(), Some(TradeSide::Buy));
        assert_eq!(trade.id(), Some("42"));
        let no_id = Trade::new(0, 1.0, 1.0, None, None::<String>).expect("no id");
        assert_eq!(no_id.id(), None);
        let blank_id =
            Trade::new(0, 1.0, 1.0, Some(TradeSide::Sell), Some("   ")).expect("blank id is none");
        assert_eq!(blank_id.id(), None);
    }

    #[test]
    fn non_finite_and_non_positive_values_are_rejected() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                Trade::new(0, bad, 1.0, None, None::<String>),
                Err(TradeError::NonFinite("price"))
            );
            assert_eq!(
                Trade::new(0, 1.0, bad, None, None::<String>),
                Err(TradeError::NonFinite("quantity"))
            );
        }
        for bad in [0.0, -1.0] {
            assert_eq!(
                Trade::new(0, bad, 1.0, None, None::<String>),
                Err(TradeError::NonPositive("price"))
            );
            assert_eq!(
                Trade::new(0, 1.0, bad, None, None::<String>),
                Err(TradeError::NonPositive("quantity"))
            );
        }
    }

    #[test]
    fn invalid_ids_are_rejected() {
        let long = "x".repeat(Trade::MAX_ID_BYTES + 1);
        assert_eq!(
            Trade::new(0, 1.0, 1.0, None, Some(long)),
            Err(TradeError::InvalidId)
        );
        assert_eq!(
            Trade::new(0, 1.0, 1.0, None, Some("a\nb")),
            Err(TradeError::InvalidId)
        );
    }
}
