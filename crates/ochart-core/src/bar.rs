use std::fmt;

use crate::series::SeriesKey;

/// UTC epoch milliseconds representing the bar open time.
pub type Time = i64;

/// Error returned when OHLCV values cannot form a valid bar.
#[derive(Debug, Clone, PartialEq)]
pub enum BarError {
    /// The named field was NaN or infinite.
    NonFinite(&'static str),
    /// Volume was negative.
    NegativeVolume,
    /// High/low did not contain open and close, or low exceeded high.
    InconsistentRange,
}

impl fmt::Display for BarError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite(field) => write!(formatter, "{field} must be finite"),
            Self::NegativeVolume => formatter.write_str("volume must not be negative"),
            Self::InconsistentRange => {
                formatter.write_str("high/low range must contain open and close with low <= high")
            }
        }
    }
}

impl std::error::Error for BarError {}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Ohlcv {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

impl Ohlcv {
    fn new(open: f64, high: f64, low: f64, close: f64, volume: f64) -> Result<Self, BarError> {
        for (name, value) in [
            ("open", open),
            ("high", high),
            ("low", low),
            ("close", close),
            ("volume", volume),
        ] {
            if !value.is_finite() {
                return Err(BarError::NonFinite(name));
            }
        }
        if volume < 0.0 {
            return Err(BarError::NegativeVolume);
        }
        if high < low || high < open || high < close || low > open || low > close {
            return Err(BarError::InconsistentRange);
        }
        Ok(Self {
            open,
            high,
            low,
            close,
            volume,
        })
    }

    const fn open(&self) -> f64 {
        self.open
    }

    const fn high(&self) -> f64 {
        self.high
    }

    const fn low(&self) -> f64 {
        self.low
    }

    const fn close(&self) -> f64 {
        self.close
    }

    const fn volume(&self) -> f64 {
        self.volume
    }
}

/// A validated, completed OHLCV candle that is safe to persist as history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosedBar {
    time: Time,
    ohlcv: Ohlcv,
}

impl ClosedBar {
    /// Creates a validated closed bar.
    ///
    /// All values must be finite, volume must be non-negative, and `high >= low` must contain
    /// both `open` and `close`.
    pub fn new(
        time: Time,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    ) -> Result<Self, BarError> {
        Ok(Self {
            time,
            ohlcv: Ohlcv::new(open, high, low, close, volume)?,
        })
    }

    /// Bar open time in UTC epoch milliseconds.
    pub const fn time(&self) -> Time {
        self.time
    }

    /// Opening price of the bar.
    pub const fn open(&self) -> f64 {
        self.ohlcv.open()
    }

    /// Highest price of the bar.
    pub const fn high(&self) -> f64 {
        self.ohlcv.high()
    }

    /// Lowest price of the bar.
    pub const fn low(&self) -> f64 {
        self.ohlcv.low()
    }

    /// Closing price of the bar.
    pub const fn close(&self) -> f64 {
        self.ohlcv.close()
    }

    /// Traded volume of the bar.
    pub const fn volume(&self) -> f64 {
        self.ohlcv.volume()
    }
}

/// A validated, provisional OHLCV update for the current forming bar.
///
/// Forming bars are never persisted as closed history, replayed or used to trigger bar-close
/// alerts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormingBar {
    time: Time,
    ohlcv: Ohlcv,
}

impl FormingBar {
    /// Creates a validated forming bar with the same value rules as `ClosedBar`.
    pub fn new(
        time: Time,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    ) -> Result<Self, BarError> {
        Ok(Self {
            time,
            ohlcv: Ohlcv::new(open, high, low, close, volume)?,
        })
    }

    /// Bar open time in UTC epoch milliseconds.
    pub const fn time(&self) -> Time {
        self.time
    }

    /// Opening price of the forming bar.
    pub const fn open(&self) -> f64 {
        self.ohlcv.open()
    }

    /// Highest price seen so far in the forming bar.
    pub const fn high(&self) -> f64 {
        self.ohlcv.high()
    }

    /// Lowest price seen so far in the forming bar.
    pub const fn low(&self) -> f64 {
        self.ohlcv.low()
    }

    /// Latest price of the forming bar.
    pub const fn close(&self) -> f64 {
        self.ohlcv.close()
    }

    /// Volume accumulated so far in the forming bar.
    pub const fn volume(&self) -> f64 {
        self.ohlcv.volume()
    }
}

/// A single bar event emitted by a data adapter.
#[derive(Debug, Clone, PartialEq)]
pub enum BarUpdate {
    /// A provisional update for the current forming bar.
    Forming(SeriesKey, FormingBar),
    /// A completed bar that is safe to persist as history.
    Closed(SeriesKey, ClosedBar),
}

impl BarUpdate {
    /// Returns the series this update belongs to.
    pub fn series(&self) -> &SeriesKey {
        match self {
            Self::Forming(series, _) | Self::Closed(series, _) => series,
        }
    }

    /// Returns whether this update is for a provisional forming bar.
    pub fn is_forming(&self) -> bool {
        matches!(self, Self::Forming(..))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeframe::Timeframe;

    #[test]
    fn valid_flat_bar_is_accepted() {
        let bar = ClosedBar::new(1_000, 10.0, 10.0, 10.0, 10.0, 0.0).expect("valid bar");
        assert_eq!(bar.time(), 1_000);
        assert_eq!(bar.open(), 10.0);
        assert_eq!(bar.high(), 10.0);
        assert_eq!(bar.low(), 10.0);
        assert_eq!(bar.close(), 10.0);
        assert_eq!(bar.volume(), 0.0);
    }

    #[test]
    fn non_finite_values_are_rejected_for_each_field() {
        let valid = [10.0, 12.0, 8.0, 11.0, 100.0];
        let names = ["open", "high", "low", "close", "volume"];
        for (index, name) in names.into_iter().enumerate() {
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let mut values = valid;
                values[index] = bad;
                let result =
                    ClosedBar::new(0, values[0], values[1], values[2], values[3], values[4]);
                assert_eq!(result, Err(BarError::NonFinite(name)));
            }
        }
    }

    #[test]
    fn negative_volume_is_rejected() {
        assert_eq!(
            FormingBar::new(0, 10.0, 12.0, 8.0, 11.0, -1.0),
            Err(BarError::NegativeVolume)
        );
    }

    #[test]
    fn inconsistent_ranges_are_rejected() {
        // high below the close
        assert_eq!(
            ClosedBar::new(0, 10.0, 10.5, 8.0, 11.0, 1.0),
            Err(BarError::InconsistentRange)
        );
        // low above the open
        assert_eq!(
            ClosedBar::new(0, 10.0, 12.0, 10.5, 11.0, 1.0),
            Err(BarError::InconsistentRange)
        );
        // high below low
        assert_eq!(
            ClosedBar::new(0, 10.0, 9.0, 10.0, 10.0, 1.0),
            Err(BarError::InconsistentRange)
        );
    }

    #[test]
    fn bar_updates_expose_series_and_forming_state() {
        let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid key");
        let closed = ClosedBar::new(0, 10.0, 12.0, 8.0, 11.0, 5.0).expect("valid closed bar");
        let forming =
            FormingBar::new(60_000, 11.0, 11.5, 10.5, 11.2, 1.0).expect("valid forming bar");

        let closed_update = BarUpdate::Closed(series.clone(), closed);
        let forming_update = BarUpdate::Forming(series.clone(), forming);

        assert_eq!(closed_update.series(), &series);
        assert!(!closed_update.is_forming());
        assert_eq!(forming_update.series(), &series);
        assert!(forming_update.is_forming());
    }
}
