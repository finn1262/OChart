use std::fmt;
use std::str::FromStr;

/// Smallest supported tick-bar count (one bar per trade).
pub const MIN_TICKS_PER_BAR: u32 = 1;
/// Largest supported custom tick-bar count.
pub const MAX_TICKS_PER_BAR: u32 = 1_000_000;

/// Canonical chart timeframe supported by OChart.
///
/// The eight time timeframes (`M1`..`W1`) bucket trades/candles by UTC epoch-aligned
/// duration. `Ticks(n)` builds bars from `n` raw trades instead (open time = first trade
/// time, no duration or UTC bucket); see [`Timeframe::is_tick`]. Tick timeframes are only
/// available for sources with a public trade feed.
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
    /// Tick bars: one bar per `n` trades (`MIN_TICKS_PER_BAR..=MAX_TICKS_PER_BAR`).
    Ticks(u32),
}

impl Timeframe {
    /// All supported time timeframes in ascending duration order.
    ///
    /// Tick timeframes are not part of `ALL`: adapters map these eight timeframes in
    /// `VenueDescriptor` and tick intervals are a separate capability (trade feeds).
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

    /// The built-in tick presets offered by the timeframe selector (1T, 10T, 100T, 1000T).
    pub const TICK_PRESETS: [Self; 4] = [
        Self::Ticks(1),
        Self::Ticks(10),
        Self::Ticks(100),
        Self::Ticks(1000),
    ];

    /// Creates a validated tick timeframe for `count` trades per bar.
    ///
    /// Returns `None` when `count` is outside `MIN_TICKS_PER_BAR..=MAX_TICKS_PER_BAR`.
    pub const fn ticks(count: u32) -> Option<Self> {
        if count >= MIN_TICKS_PER_BAR && count <= MAX_TICKS_PER_BAR {
            Some(Self::Ticks(count))
        } else {
            None
        }
    }

    /// Returns true for tick timeframes (`1T`, `10T`, custom `<N>T`).
    pub const fn is_tick(self) -> bool {
        matches!(self, Self::Ticks(_))
    }

    /// Number of trades per bar for a tick timeframe, or `None` for time timeframes.
    pub const fn tick_count(self) -> Option<u32> {
        match self {
            Self::Ticks(count) => Some(count),
            _ => None,
        }
    }

    /// Canonical code used by the CLI, configuration, storage and cache keys (for example
    /// `"1m"` or `"10T"`).
    pub fn code(self) -> String {
        match self {
            Self::M1 => String::from("1m"),
            Self::M5 => String::from("5m"),
            Self::M15 => String::from("15m"),
            Self::M30 => String::from("30m"),
            Self::H1 => String::from("1h"),
            Self::H4 => String::from("4h"),
            Self::D1 => String::from("1d"),
            Self::W1 => String::from("1w"),
            Self::Ticks(count) => format!("{count}T"),
        }
    }

    /// Nominal duration of one bar in milliseconds, or `None` for tick timeframes (their
    /// bars are defined by trade count, not elapsed time).
    pub const fn duration_ms(self) -> Option<i64> {
        const MINUTE: i64 = 60_000;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        match self {
            Self::M1 => Some(MINUTE),
            Self::M5 => Some(5 * MINUTE),
            Self::M15 => Some(15 * MINUTE),
            Self::M30 => Some(30 * MINUTE),
            Self::H1 => Some(HOUR),
            Self::H4 => Some(4 * HOUR),
            Self::D1 => Some(DAY),
            Self::W1 => Some(7 * DAY),
            Self::Ticks(_) => None,
        }
    }

    /// Start of the UTC epoch-aligned bucket that contains `time`.
    ///
    /// Buckets are aligned to the Unix epoch (1 January 1970 00:00:00 UTC); local timezones and
    /// trading sessions never affect bucketing. Returns `None` for tick timeframes (which have
    /// no time buckets) and when the bucket start would fall outside the representable `i64`
    /// range.
    pub fn bucket_start(self, time: i64) -> Option<i64> {
        let duration = self.duration_ms()?;
        time.checked_sub(time.rem_euclid(duration))
    }
}

impl fmt::Display for Timeframe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.code())
    }
}

impl FromStr for Timeframe {
    type Err = TimeframeParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if let Some(timeframe) = Self::ALL
            .into_iter()
            .find(|timeframe| timeframe.code() == input)
        {
            return Ok(timeframe);
        }
        if let Some(digits) = input.strip_suffix('T')
            && !digits.is_empty()
            && digits.len() <= 7
            && !(digits.len() > 1 && digits.starts_with('0'))
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(count) = digits.parse::<u32>()
            && let Some(timeframe) = Self::ticks(count)
        {
            return Ok(timeframe);
        }
        Err(TimeframeParseError {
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
            "unsupported timeframe '{}'; expected one of: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w or <N>T (1..=1000000 trades per bar)",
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
            assert!(!timeframe.is_tick());
            assert_eq!(timeframe.tick_count(), None);
            let duration = timeframe.duration_ms().expect("timeframes have a duration");
            assert!(duration > previous_duration);
            previous_duration = duration;
        }
        assert_eq!(Timeframe::ALL.len(), 8);
        assert_eq!(Timeframe::TICK_PRESETS.len(), 4);
    }

    #[test]
    fn invalid_code_is_rejected_with_clear_error() {
        let error = "2h".parse::<Timeframe>().expect_err("2h is unsupported");
        assert_eq!(error.input(), "2h");
        assert!(error.to_string().contains("unsupported timeframe '2h'"));
        assert!(error.to_string().contains("<N>T"));
    }

    #[test]
    fn tick_codes_presets_custom_and_bounds_round_trip() {
        for preset in Timeframe::TICK_PRESETS {
            let code = preset.code();
            assert_eq!(code.to_ascii_uppercase(), code);
            let parsed: Timeframe = code.parse().expect("preset parses");
            assert_eq!(parsed, preset);
            assert!(parsed.is_tick());
            assert!(parsed.tick_count().is_some());
            assert_eq!(parsed.duration_ms(), None);
            assert_eq!(parsed.bucket_start(1_767_225_600_000), None);
            assert_eq!(parsed.to_string(), code);
        }
        assert_eq!(Timeframe::Ticks(1).code(), "1T");
        assert_eq!(Timeframe::Ticks(10).code(), "10T");
        assert_eq!(Timeframe::Ticks(100).code(), "100T");
        assert_eq!(Timeframe::Ticks(1000).code(), "1000T");
        assert_eq!(Timeframe::Ticks(7).code(), "7T");
        assert_eq!(Timeframe::Ticks(1_000_000).code(), "1000000T");
        assert_eq!(
            "7T".parse::<Timeframe>().expect("custom"),
            Timeframe::Ticks(7)
        );
        assert_eq!(
            "1000000T".parse::<Timeframe>().expect("max"),
            Timeframe::Ticks(1_000_000)
        );
        assert_eq!(Timeframe::ticks(0), None);
        assert_eq!(Timeframe::ticks(1_000_001), None);
        assert_eq!(Timeframe::ticks(3), Some(Timeframe::Ticks(3)));
        assert_eq!(Timeframe::Ticks(3).tick_count(), Some(3));
        assert!(!Timeframe::M1.is_tick());
    }

    #[test]
    fn malformed_tick_codes_are_rejected_cleanly() {
        for bad in [
            "T",
            "0T",
            "00T",
            "01T",
            "010T",
            "-1T",
            "+1T",
            "1t",
            "1 T",
            "1T ",
            " 1T",
            "1000001T",
            "99999999T",
            "1.5T",
            "1TT",
            "1MT",
            "T1",
        ] {
            assert!(
                bad.parse::<Timeframe>().is_err(),
                "{bad:?} must be rejected"
            );
        }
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
            Some(new_year_2026 - Timeframe::W1.duration_ms().expect("week"))
        );
    }

    #[test]
    fn bucket_start_reports_unrepresentable_low_time() {
        assert_eq!(Timeframe::M1.bucket_start(i64::MIN), None);
    }
}
