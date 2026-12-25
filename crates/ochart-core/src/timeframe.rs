use std::fmt;
use std::str::FromStr;

/// Canonical chart timeframe supported by OChart v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Timeframe {
    /// One minute.
    M1,
    /// Five minutes.
    M5,
    /// Fifteen minutes.
    M15,
    /// Thirty minutes.
    M30,
    /// One hour.
    H1,
    /// Four hours.
    H4,
    /// One day.
    D1,
    /// One week.
    W1,
}

impl Timeframe {
    /// All supported timeframes in ascending duration order.
    pub const ALL: [Self; 8] = [
        Self::M1,
        Self::M5,
        Self::M15,
        Self::M30,
        Self::H1,
        Self::H4,
        Self::D1,
        Self::W1,
    ];

    /// Canonical lowercase code used by the CLI, configuration and storage (for example "1m").
    pub const fn code(self) -> &'static str {
        match self {
            Self::M1 => "1m",
            Self::M5 => "5m",
            Self::M15 => "15m",
            Self::M30 => "30m",
            Self::H1 => "1h",
            Self::H4 => "4h",
            Self::D1 => "1d",
            Self::W1 => "1w",
        }
    }

    /// Nominal duration of one bar in milliseconds.
    pub const fn duration_ms(self) -> i64 {
        const MINUTE: i64 = 60_000;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        match self {
            Self::M1 => MINUTE,
            Self::M5 => 5 * MINUTE,
            Self::M15 => 15 * MINUTE,
            Self::M30 => 30 * MINUTE,
            Self::H1 => HOUR,
            Self::H4 => 4 * HOUR,
            Self::D1 => DAY,
            Self::W1 => 7 * DAY,
        }
    }

    /// Start of the UTC epoch-aligned bucket that contains `time`.
    ///
    /// Buckets are aligned to the Unix epoch (1 January 1970 00:00:00 UTC); local timezones and
    /// trading sessions never affect bucketing. Returns `None` when the bucket start would fall
    /// outside the representable `i64` range.
    pub fn bucket_start(self, time: i64) -> Option<i64> {
        let duration = self.duration_ms();
        time.checked_sub(time.rem_euclid(duration))
    }
}

impl fmt::Display for Timeframe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl FromStr for Timeframe {
    type Err = TimeframeParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|timeframe| timeframe.code() == input)
            .ok_or_else(|| TimeframeParseError {
                input: input.to_owned(),
            })
    }
}

/// Error returned when a timeframe code is not one of the supported values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeframeParseError {
    input: String,
}

impl TimeframeParseError {
    /// The rejected input string.
    pub fn input(&self) -> &str {
        &self.input
    }
}

impl fmt::Display for TimeframeParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "unsupported timeframe '{}'; expected one of: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w",
            self.input
        )
    }
}

impl std::error::Error for TimeframeParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_are_ordered_by_duration() {
        let mut previous_duration = 0;
        for timeframe in Timeframe::ALL {
            let parsed: Timeframe = timeframe.code().parse().expect("canonical code parses");
            assert_eq!(parsed, timeframe);
            assert_eq!(timeframe.to_string(), timeframe.code());
            assert!(timeframe.duration_ms() > previous_duration);
            previous_duration = timeframe.duration_ms();
        }
    }

    #[test]
    fn invalid_code_is_rejected_with_clear_error() {
        let error = "2h".parse::<Timeframe>().expect_err("2h is unsupported");
        assert_eq!(error.input(), "2h");
        assert!(error.to_string().contains("unsupported timeframe '2h'"));
    }

    #[test]
    fn bucketing_aligns_to_epoch_in_utc() {
        let one_hour = Timeframe::H1;
        assert_eq!(one_hour.bucket_start(0), Some(0));
        assert_eq!(one_hour.bucket_start(59_999), Some(0));
        assert_eq!(one_hour.bucket_start(3_600_000), Some(3_600_000));
        assert_eq!(one_hour.bucket_start(3_600_001), Some(3_600_000));
        assert_eq!(one_hour.bucket_start(-1), Some(-3_600_000));
        assert_eq!(Timeframe::M1.bucket_start(-60_001), Some(-120_000));
    }

    #[test]
    fn week_buckets_start_on_epoch_aligned_thursdays() {
        // 2026-01-01T00:00:00Z is 20,454 days after the Unix epoch, an exact multiple of 7 days.
        let new_year_2026 = 1_767_225_600_000;
        assert_eq!(
            Timeframe::W1.bucket_start(new_year_2026),
            Some(new_year_2026)
        );
        assert_eq!(
            Timeframe::W1.bucket_start(new_year_2026 - 1),
            Some(new_year_2026 - Timeframe::W1.duration_ms())
        );
    }

    #[test]
    fn bucket_start_reports_unrepresentable_low_time() {
        assert_eq!(Timeframe::M1.bucket_start(i64::MIN), None);
    }
}
