//! Market identity vocabulary shared by data adapters, caches, streams and UI labels.
//!
//! A dated futures contract is identified by its [Expiry] (a validated UTC calendar day),
//! its [MarketType], [ContractStyle] and [VolumeUnit]. These types carry no IO or OS calls.

use std::fmt;
use std::str::FromStr;

use crate::Time;
use crate::civil::{civil_from_days, days_from_civil};

const MS_PER_DAY: i64 = 86_400_000;
const MIN_EXPIRY_YEAR: i64 = 1970;
const MAX_EXPIRY_YEAR: i64 = 9999;

/// Market type of a listed instrument.
///
/// Spot pairs have no expiry; perpetuals have no expiry but carry funding-style contract
/// identity; dated futures settle on a UTC [Expiry].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MarketType {
    /// Spot pair (the default for legacy series keys and saved data).
    #[default]
    Spot,
    /// Perpetual contract with no expiry.
    Perpetual,
    /// Dated futures contract that settles on a UTC expiry date.
    Future,
}

impl MarketType {
    /// All market types in display order.
    pub const ALL: [Self; 3] = [Self::Spot, Self::Perpetual, Self::Future];

    /// Short label used by market-type badges and filters ("Spot", "Perp", "Future").
    pub const fn label(self) -> &'static str {
        match self {
            Self::Spot => "Spot",
            Self::Perpetual => "Perp",
            Self::Future => "Future",
        }
    }

    /// Stable lowercase identifier stored in symbol cache v2 files and series keys.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Perpetual => "perp",
            Self::Future => "future",
        }
    }

    /// Parses a stable lowercase cache identifier.
    pub fn from_id(text: &str) -> Option<Self> {
        match text {
            "spot" => Some(Self::Spot),
            "perp" => Some(Self::Perpetual),
            "future" => Some(Self::Future),
            _ => None,
        }
    }
}

impl fmt::Display for MarketType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

/// Settlement style of a derivative contract.
///
/// Linear contracts are quoted and margined in quote/base units (for example USDT-margined
/// futures); inverse contracts are margined in the base asset (for example BTC-margined
/// `BTCUSD_PERP`) and need inverse price/quantity handling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContractStyle {
    /// Spot pair with no contract multiplier.
    #[default]
    Spot,
    /// Linear (quote-asset settled) derivative.
    Linear,
    /// Inverse (base-asset settled) derivative.
    Inverse,
}

impl ContractStyle {
    /// All contract styles in display order.
    pub const ALL: [Self; 3] = [Self::Spot, Self::Linear, Self::Inverse];

    /// Short label for UI badges and tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Spot => "Spot",
            Self::Linear => "Linear",
            Self::Inverse => "Inverse",
        }
    }

    /// Stable lowercase identifier for persisted records.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Linear => "linear",
            Self::Inverse => "inverse",
        }
    }

    /// Parses a stable lowercase identifier.
    pub fn from_id(text: &str) -> Option<Self> {
        match text {
            "spot" => Some(Self::Spot),
            "linear" => Some(Self::Linear),
            "inverse" => Some(Self::Inverse),
            _ => None,
        }
    }
}

impl fmt::Display for ContractStyle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

/// Unit of the volume field reported by a venue for one candle or trade.
///
/// Base asset volume is uniform with OChart bars; contracts and quote-asset volume must be
/// normalised before being shown as base-asset volume (see `ochart_adapters::parse`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VolumeUnit {
    /// Volume expressed in base asset units (for example BTC).
    #[default]
    BaseAsset,
    /// Volume expressed in number of contracts; multiply by contract size for base volume.
    Contracts,
    /// Volume expressed in quote asset units (for example USD on inverse venues).
    QuoteAsset,
}

impl VolumeUnit {
    /// All volume units in display order.
    pub const ALL: [Self; 3] = [Self::BaseAsset, Self::Contracts, Self::QuoteAsset];

    /// Short label for UI badges and tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BaseAsset => "Base asset",
            Self::Contracts => "Contracts",
            Self::QuoteAsset => "Quote asset",
        }
    }

    /// Stable lowercase identifier for persisted records.
    pub const fn id(self) -> &'static str {
        match self {
            Self::BaseAsset => "base",
            Self::Contracts => "contracts",
            Self::QuoteAsset => "quote",
        }
    }

    /// Parses a stable lowercase identifier.
    pub fn from_id(text: &str) -> Option<Self> {
        match text {
            "base" => Some(Self::BaseAsset),
            "contracts" => Some(Self::Contracts),
            "quote" => Some(Self::QuoteAsset),
            _ => None,
        }
    }
}

impl fmt::Display for VolumeUnit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

/// Validated UTC settlement date of a dated futures contract (`YYYY-MM-DD`).
///
/// Stored as days since 1970-01-01 so equality, ordering and hashing are exact and no
/// invalid calendar date can be constructed. Display and parsing are validated against the
/// proleptic Gregorian calendar via [`civil_from_days`] and [`days_from_civil`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Expiry {
    days: i64,
}

impl Expiry {
    /// Parses a strict `YYYY-MM-DD` UTC calendar date.
    ///
    /// # Errors
    ///
    /// Returns [`ExpiryError::InvalidFormat`] for wrong length or non-digit characters and
    /// [`ExpiryError::InvalidDate`] for out-of-range years, months or calendar days (including
    /// non-leap February 29).
    pub fn parse(text: &str) -> Result<Self, ExpiryError> {
        let bytes = text.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes[0..4].iter().all(u8::is_ascii_digit)
            || !bytes[5..7].iter().all(u8::is_ascii_digit)
            || !bytes[8..10].iter().all(u8::is_ascii_digit)
        {
            return Err(ExpiryError::InvalidFormat);
        }
        let year = parse_digits(&bytes[0..4]);
        let month = parse_digits(&bytes[5..7]);
        let day = parse_digits(&bytes[8..10]);
        if !(MIN_EXPIRY_YEAR..=MAX_EXPIRY_YEAR).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
        {
            return Err(ExpiryError::InvalidDate);
        }
        let days = days_from_civil(year, month as u32, day as u32);
        let (civil_year, civil_month, civil_day) = civil_from_days(days);
        if (civil_year, civil_month, civil_day) != (year, month as u32, day as u32) {
            return Err(ExpiryError::InvalidDate);
        }
        Ok(Self { days })
    }

    /// Builds an expiry from days since 1970-01-01 within years 1970..=9999.
    pub fn from_days(days: i64) -> Option<Self> {
        let (year, _, _) = civil_from_days(days);
        (MIN_EXPIRY_YEAR..=MAX_EXPIRY_YEAR)
            .contains(&year)
            .then_some(Self { days })
    }

    /// UTC calendar day containing `utc_ms`.
    pub fn from_utc_ms(utc_ms: Time) -> Option<Self> {
        Self::from_days(utc_ms.div_euclid(MS_PER_DAY))
    }

    /// Days since 1970-01-01 represented by this expiry.
    pub const fn days(self) -> i64 {
        self.days
    }

    /// UTC epoch milliseconds at 00:00:00 on the expiry date.
    pub fn start_of_day_ms(self) -> Option<Time> {
        self.days.checked_mul(MS_PER_DAY)
    }

    /// UTC epoch milliseconds at 23:59:59.999 on the expiry date.
    pub fn end_of_day_ms(self) -> Option<Time> {
        self.days
            .checked_add(1)
            .and_then(|next| next.checked_mul(MS_PER_DAY))
            .and_then(|next| next.checked_sub(1))
    }

    /// True when the expiry date is strictly before the UTC date containing `now_ms`.
    ///
    /// A contract expiring today remains valid until the end of its UTC expiry day.
    pub fn is_expired_at(self, now_ms: Time) -> bool {
        self.days < now_ms.div_euclid(MS_PER_DAY)
    }
}

impl fmt::Display for Expiry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = civil_from_days(self.days);
        write!(formatter, "{year:04}-{month:02}-{day:02}")
    }
}

impl FromStr for Expiry {
    type Err = ExpiryError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

fn parse_digits(bytes: &[u8]) -> i64 {
    let mut value = 0_i64;
    for byte in bytes {
        value = value * 10 + i64::from(byte - b'0');
    }
    value
}

/// Error returned when an [`Expiry`] string is not a valid UTC calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiryError {
    /// The text was not shaped `YYYY-MM-DD` with ASCII digits.
    InvalidFormat,
    /// The calendar date does not exist or is outside years 1970..=9999.
    InvalidDate,
}

impl fmt::Display for ExpiryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat => formatter.write_str("expiry must use YYYY-MM-DD"),
            Self::InvalidDate => formatter.write_str("expiry is not a valid UTC calendar date"),
        }
    }
}

impl std::error::Error for ExpiryError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_type_ids_and_labels_round_trip() {
        for kind in MarketType::ALL {
            assert_eq!(MarketType::from_id(kind.id()), Some(kind));
            assert!(!kind.label().is_empty());
        }
        assert_eq!(MarketType::default(), MarketType::Spot);
        assert_eq!(MarketType::Perpetual.to_string(), "perp");
        assert_eq!(MarketType::Future.label(), "Future");
        assert_eq!(MarketType::from_id("option"), None);
    }

    #[test]
    fn contract_style_and_volume_unit_ids_round_trip() {
        for style in ContractStyle::ALL {
            assert_eq!(ContractStyle::from_id(style.id()), Some(style));
        }
        for unit in VolumeUnit::ALL {
            assert_eq!(VolumeUnit::from_id(unit.id()), Some(unit));
        }
        assert_eq!(ContractStyle::default(), ContractStyle::Spot);
        assert_eq!(VolumeUnit::default(), VolumeUnit::BaseAsset);
        assert_eq!(ContractStyle::Inverse.label(), "Inverse");
        assert_eq!(VolumeUnit::Contracts.label(), "Contracts");
    }

    #[test]
    fn expiry_validates_calendar_dates_and_formats_back() {
        for text in ["1970-01-01", "2024-02-29", "2026-03-27", "2099-12-31"] {
            let expiry = Expiry::parse(text).expect("valid expiry");
            assert_eq!(expiry.to_string(), text);
            assert_eq!(Expiry::from_days(expiry.days()), Some(expiry));
        }
        assert_eq!(
            Expiry::parse("2026-03-27")
                .expect("expiry")
                .start_of_day_ms(),
            Some(1_774_569_600_000)
        );
        assert_eq!(
            Expiry::parse("2026-03-27").expect("expiry").end_of_day_ms(),
            Some(1_774_655_999_999)
        );
        for bad in [
            "",
            "2026-3-27",
            "2026-03-27T00:00:00Z",
            "26-03-27",
            "2026/03/27",
            "2026-00-01",
            "2026-13-01",
            "2026-04-31",
            "2025-02-29",
            "1969-12-31",
            "10000-01-01",
            "2026-03-2a",
        ] {
            assert!(Expiry::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn expiry_expiration_uses_end_of_utc_day() {
        let expiry = Expiry::parse("2026-03-27").expect("expiry");
        assert!(!expiry.is_expired_at(expiry.start_of_day_ms().expect("start")));
        assert!(!expiry.is_expired_at(expiry.end_of_day_ms().expect("end")));
        assert!(expiry.is_expired_at(expiry.end_of_day_ms().expect("end") + 1));
        assert_eq!(
            Expiry::from_utc_ms(0),
            Some(Expiry::parse("1970-01-01").expect("epoch"))
        );
    }
}
