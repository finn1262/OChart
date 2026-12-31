use std::fmt;
use std::str::FromStr;

use crate::civil::{TimeZone, Weekday, days_from_civil, utc_parts};

/// Smallest supported tick-bar count (one bar per trade).
pub const MIN_TICKS_PER_BAR: u32 = 1;
/// Largest supported custom tick-bar count.
pub const MAX_TICKS_PER_BAR: u32 = 1_000_000;
/// Smallest supported second interval (1s).
pub const MIN_SECONDS_PER_BAR: u32 = 1;
/// Largest supported custom second interval (1D = 86400s).
pub const MAX_SECONDS_PER_BAR: u32 = 86_400;
/// Smallest supported custom minute interval (1m).
pub const MIN_MINUTES_PER_BAR: u32 = 1;
/// Largest supported custom minute interval.
pub const MAX_MINUTES_PER_BAR: u32 = 10_000;
/// Smallest supported custom hour interval (1h).
pub const MIN_HOURS_PER_BAR: u32 = 1;
/// Largest supported custom hour interval.
pub const MAX_HOURS_PER_BAR: u32 = 2_400;
/// Smallest supported custom day interval (1D).
pub const MIN_DAYS_PER_BAR: u32 = 1;
/// Largest supported custom day interval (100 years).
pub const MAX_DAYS_PER_BAR: u32 = 36_500;
/// Smallest supported custom week interval (1W).
pub const MIN_WEEKS_PER_BAR: u32 = 1;
/// Largest supported custom week interval (5214W = 36498D).
pub const MAX_WEEKS_PER_BAR: u32 = 5_214;
/// Smallest supported calendar-month interval (1M).
pub const MIN_MONTHS_PER_BAR: u32 = 1;
/// Largest supported calendar-month interval (10 years).
pub const MAX_MONTHS_PER_BAR: u32 = 120;
/// Smallest supported range-bar size in minimum ticks (1R).
pub const MIN_RANGES_PER_BAR: u32 = 1;
/// Largest supported custom range-bar size in minimum ticks.
pub const MAX_RANGES_PER_BAR: u32 = 1_000_000;

const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60 * SECOND_MS;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// Exchange session calendar used to align candle boundaries to a venue's trading rules.
///
/// Stored bar times remain UTC epoch milliseconds; a session calendar is a pure view/bucketing
/// rule and never mutates stored data. Unknown bundled timezone names are rejected by
/// [`SessionCalendar::new`]. DST transitions are resolved deterministically from the bundled
/// IANA tzdata with no operating-system calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionCalendar {
    timezone: &'static str,
    open_minute_local: u16,
    week_start: Weekday,
}

impl SessionCalendar {
    /// Creates a session calendar for a bundled IANA timezone and a local session open minute.
    ///
    /// Returns `None` for an unknown timezone or an open minute outside `0..=1439`.
    pub fn new(
        timezone: &'static str,
        open_minute_local: u16,
        week_start: Weekday,
    ) -> Option<Self> {
        if open_minute_local >= 1_440 || TimeZone::bundled(timezone).is_none() {
            return None;
        }
        Some(Self {
            timezone,
            open_minute_local,
            week_start,
        })
    }

    /// UTC midnight session calendar with Monday week starts (calendar weeks).
    pub const fn utc() -> Self {
        Self {
            timezone: "UTC",
            open_minute_local: 0,
            week_start: Weekday::Monday,
        }
    }

    /// Bundled IANA timezone name of the session.
    pub const fn timezone_name(self) -> &'static str {
        self.timezone
    }

    /// Local minute of day (`0..1440`) at which a trading day opens.
    pub const fn open_minute_local(self) -> u16 {
        self.open_minute_local
    }

    /// Weekday on which weekly buckets open.
    pub const fn week_start(self) -> Weekday {
        self.week_start
    }

    /// Bundled timezone implementing this calendar.
    pub fn zone(self) -> &'static TimeZone {
        TimeZone::bundled(self.timezone).unwrap_or_else(TimeZone::utc)
    }

    fn open_ms_local(self) -> i64 {
        i64::from(self.open_minute_local) * MINUTE_MS
    }

    fn weekday_index(self) -> i64 {
        match self.week_start {
            Weekday::Monday => 0,
            Weekday::Tuesday => 1,
            Weekday::Wednesday => 2,
            Weekday::Thursday => 3,
            Weekday::Friday => 4,
            Weekday::Saturday => 5,
            Weekday::Sunday => 6,
        }
    }
}

/// Canonical chart timeframe supported by OChart.
///
/// The eight legacy time timeframes (`M1`..`W1`) bucket bars by epoch-aligned UTC duration and
/// keep their original canonical codes (`"1m"`..`"1w"`) for storage and cache compatibility.
/// Parameterized variants cover the full TradingView-style interval catalogue: seconds,
/// arbitrary minutes/hours/days, calendar months, N-trade tick bars and N-minimum-tick range
/// bars. Tick and range timeframes are built from raw trades only, have no duration or UTC
/// bucket, and are available only for venues with a public trade feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Timeframe {
    /// Seconds: `1s`..`86400s` (presets `1s`, `5s`, `10s`, `15s`, `30s`, `45s`).
    Seconds(u32),
    /// One minute (legacy canonical code `"1m"`).
    M1,
    /// Five minutes (legacy canonical code `"5m"`).
    M5,
    /// Fifteen minutes (legacy canonical code `"15m"`).
    M15,
    /// Thirty minutes (legacy canonical code `"30m"`).
    M30,
    /// Arbitrary minute interval other than the legacy presets (`2m`, `3m`, `10m`, `45m`, ...).
    Minutes(u32),
    /// One hour (legacy canonical code `"1h"`).
    H1,
    /// Four hours (legacy canonical code `"4h"`).
    H4,
    /// Arbitrary hour interval other than the legacy presets (`2h`, `3h`, ...).
    Hours(u32),
    /// One UTC day (legacy canonical code `"1d"`, displayed as `1D`).
    D1,
    /// One epoch-aligned week (legacy canonical code `"1w"`, displayed as `1W`).
    W1,
    /// Arbitrary day interval (`2D`, `3D`, ...); `1D` canonicalizes to [`Timeframe::D1`].
    Days(u32),
    /// Arbitrary week interval (`2W`, `3W`, ...); `1W` canonicalizes to [`Timeframe::W1`].
    Weeks(u32),
    /// Calendar-month interval (`1M`, `3M`, `6M`, `12M`, custom `<N>M`).
    Months(u32),
    /// Tick bars: one bar per `n` trades (`MIN_TICKS_PER_BAR..=MAX_TICKS_PER_BAR`).
    Ticks(u32),
    /// Range bars: one bar per `n` minimum ticks (`MIN_RANGES_PER_BAR..=MAX_RANGES_PER_BAR`).
    Ranges(u32),
}

impl Timeframe {
    /// Legacy eight candle timeframes mapped by every venue descriptor.
    ///
    /// Kept unchanged for storage, cache and descriptor compatibility. Use [`Self::ALL_PRESETS`]
    /// or [`Self::GROUPS`] for the complete interval catalogue.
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

    /// Seconds presets grouped under SECONDS (P3-01).
    pub const SECONDS_PRESETS: [Self; 6] = [
        Self::Seconds(1),
        Self::Seconds(5),
        Self::Seconds(10),
        Self::Seconds(15),
        Self::Seconds(30),
        Self::Seconds(45),
    ];
    /// Minutes presets grouped under MINUTES (P3-02).
    pub const MINUTES_PRESETS: [Self; 8] = [
        Self::M1,
        Self::Minutes(2),
        Self::Minutes(3),
        Self::M5,
        Self::Minutes(10),
        Self::M15,
        Self::M30,
        Self::Minutes(45),
    ];
    /// Hours presets grouped under HOURS (P3-03).
    pub const HOURS_PRESETS: [Self; 4] = [Self::H1, Self::Hours(2), Self::Hours(3), Self::H4];
    /// Days-and-longer presets grouped under DAYS (P3-04).
    pub const DAY_PRESETS: [Self; 6] = [
        Self::D1,
        Self::W1,
        Self::Months(1),
        Self::Months(3),
        Self::Months(6),
        Self::Months(12),
    ];
    /// Built-in tick presets offered by the timeframe selector (P3-05).
    pub const TICK_PRESETS: [Self; 4] = [
        Self::Ticks(1),
        Self::Ticks(10),
        Self::Ticks(100),
        Self::Ticks(1000),
    ];
    /// Built-in range presets offered by the timeframe selector (P3-06).
    pub const RANGE_PRESETS: [Self; 4] = [
        Self::Ranges(1),
        Self::Ranges(10),
        Self::Ranges(100),
        Self::Ranges(1000),
    ];

    /// Complete interval catalogue grouped by dropdown section, in display order.
    pub const GROUPS: [(&'static str, &'static [Self]); 6] = [
        ("SECONDS", &Self::SECONDS_PRESETS),
        ("MINUTES", &Self::MINUTES_PRESETS),
        ("HOURS", &Self::HOURS_PRESETS),
        ("DAYS", &Self::DAY_PRESETS),
        ("TICKS", &Self::TICK_PRESETS),
        ("RANGES", &Self::RANGE_PRESETS),
    ];

    /// Default starred favourites (P3-08): `1m, 5m, 15m, 1h, 4h, 1D, 1W, 1M`.
    pub const DEFAULT_FAVORITES: [Self; 8] = [
        Self::M1,
        Self::M5,
        Self::M15,
        Self::H1,
        Self::H4,
        Self::D1,
        Self::W1,
        Self::Months(1),
    ];

    /// Flat list of every preset in [`Self::GROUPS`] order.
    pub const ALL_PRESETS: [Self; 32] = [
        Self::Seconds(1),
        Self::Seconds(5),
        Self::Seconds(10),
        Self::Seconds(15),
        Self::Seconds(30),
        Self::Seconds(45),
        Self::M1,
        Self::Minutes(2),
        Self::Minutes(3),
        Self::M5,
        Self::Minutes(10),
        Self::M15,
        Self::M30,
        Self::Minutes(45),
        Self::H1,
        Self::Hours(2),
        Self::Hours(3),
        Self::H4,
        Self::D1,
        Self::W1,
        Self::Months(1),
        Self::Months(3),
        Self::Months(6),
        Self::Months(12),
        Self::Ticks(1),
        Self::Ticks(10),
        Self::Ticks(100),
        Self::Ticks(1000),
        Self::Ranges(1),
        Self::Ranges(10),
        Self::Ranges(100),
        Self::Ranges(1000),
    ];

    /// Creates a validated second timeframe (`1..=86400` seconds per bar).
    pub const fn seconds(count: u32) -> Option<Self> {
        if count >= MIN_SECONDS_PER_BAR && count <= MAX_SECONDS_PER_BAR {
            Some(Self::Seconds(count))
        } else {
            None
        }
    }

    /// Creates a validated minute timeframe (`1..=10000` minutes per bar).
    pub const fn minutes(count: u32) -> Option<Self> {
        if count >= MIN_MINUTES_PER_BAR && count <= MAX_MINUTES_PER_BAR {
            Some(canonical_minutes(count))
        } else {
            None
        }
    }

    /// Creates a validated hour timeframe (`1..=2400` hours per bar).
    pub const fn hours(count: u32) -> Option<Self> {
        if count >= MIN_HOURS_PER_BAR && count <= MAX_HOURS_PER_BAR {
            Some(canonical_hours(count))
        } else {
            None
        }
    }

    /// Creates a validated day timeframe (`1..=36500` calendar days per bar).
    pub const fn days(count: u32) -> Option<Self> {
        if count >= MIN_DAYS_PER_BAR && count <= MAX_DAYS_PER_BAR {
            Some(canonical_days(count))
        } else {
            None
        }
    }

    /// Creates a validated week timeframe (`1..=5214` weeks per bar).
    pub const fn weeks(count: u32) -> Option<Self> {
        if count >= MIN_WEEKS_PER_BAR && count <= MAX_WEEKS_PER_BAR {
            Some(if count == 1 {
                Self::W1
            } else {
                Self::Weeks(count)
            })
        } else {
            None
        }
    }

    /// Creates a validated calendar-month timeframe (`1..=120` months per bar).
    pub const fn months(count: u32) -> Option<Self> {
        if count >= MIN_MONTHS_PER_BAR && count <= MAX_MONTHS_PER_BAR {
            Some(Self::Months(count))
        } else {
            None
        }
    }

    /// Creates a validated tick timeframe for `count` trades per bar.
    pub const fn ticks(count: u32) -> Option<Self> {
        if count >= MIN_TICKS_PER_BAR && count <= MAX_TICKS_PER_BAR {
            Some(Self::Ticks(count))
        } else {
            None
        }
    }

    /// Creates a validated range timeframe for `count` minimum ticks per bar.
    pub const fn ranges(count: u32) -> Option<Self> {
        if count >= MIN_RANGES_PER_BAR && count <= MAX_RANGES_PER_BAR {
            Some(Self::Ranges(count))
        } else {
            None
        }
    }

    /// Returns true for tick timeframes (`1T`, `10T`, custom `<N>T`).
    pub const fn is_tick(self) -> bool {
        matches!(self, Self::Ticks(_))
    }

    /// Returns true for range timeframes (`1R`, `10R`, custom `<N>R`).
    pub const fn is_range(self) -> bool {
        matches!(self, Self::Ranges(_))
    }

    /// Returns true for second timeframes (`1s`, `5s`, custom `<N>s`).
    pub const fn is_seconds(self) -> bool {
        matches!(self, Self::Seconds(_))
    }

    /// Returns true for intervals defined by raw trades rather than elapsed time.
    pub const fn is_trade_defined(self) -> bool {
        self.is_tick() || self.is_range()
    }

    /// Returns true for time intervals (seconds, minutes, hours, days, weeks, calendar months).
    pub const fn is_time(self) -> bool {
        !self.is_trade_defined()
    }

    /// Returns true for intervals whose exact boundaries depend on a calendar (month multiples).
    pub const fn is_calendar(self) -> bool {
        matches!(self, Self::Months(_))
    }

    /// Number of trades per bar for a tick timeframe, or `None` otherwise.
    pub const fn tick_count(self) -> Option<u32> {
        match self {
            Self::Ticks(count) => Some(count),
            _ => None,
        }
    }

    /// Number of minimum price ticks per bar for a range timeframe, or `None` otherwise.
    pub const fn range_count(self) -> Option<u32> {
        match self {
            Self::Ranges(count) => Some(count),
            _ => None,
        }
    }

    /// Nominal seconds per bar, or `None` for trade-defined intervals.
    pub const fn nominal_seconds(self) -> Option<i64> {
        match self {
            Self::Seconds(count) => Some(count as i64),
            Self::M1 | Self::Minutes(1) => Some(60),
            Self::M5 => Some(300),
            Self::M15 => Some(900),
            Self::M30 => Some(1_800),
            Self::Minutes(count) => Some(count as i64 * 60),
            Self::H1 | Self::Hours(1) => Some(3_600),
            Self::H4 => Some(14_400),
            Self::Hours(count) => Some(count as i64 * 3_600),
            Self::D1 | Self::Days(1) => Some(86_400),
            Self::W1 => Some(7 * 86_400),
            Self::Days(count) => Some(count as i64 * 86_400),
            Self::Weeks(count) => Some(count as i64 * 7 * 86_400),
            Self::Months(count) => Some(count as i64 * 2_592_000),
            Self::Ticks(_) | Self::Ranges(_) => None,
        }
    }

    /// Canonical code used by the CLI, configuration, storage and cache keys (for example
    /// `"1m"`, `"5s"`, `"3M"`, `"10T"` or `"10R"`).
    ///
    /// Legacy day/week codes stay lowercase (`"1d"`, `"1w"`) for storage compatibility; use
    /// [`Self::display_code`] for the uppercase UI labels (`1D`, `1W`, `1M`, ...).
    pub fn code(self) -> String {
        match self {
            Self::Seconds(count) => format!("{count}s"),
            Self::M1 => String::from("1m"),
            Self::M5 => String::from("5m"),
            Self::M15 => String::from("15m"),
            Self::M30 => String::from("30m"),
            Self::Minutes(count) => format!("{count}m"),
            Self::H1 => String::from("1h"),
            Self::H4 => String::from("4h"),
            Self::Hours(count) => format!("{count}h"),
            Self::D1 => String::from("1d"),
            Self::W1 => String::from("1w"),
            Self::Days(count) => format!("{count}D"),
            Self::Weeks(count) => format!("{count}W"),
            Self::Months(count) => format!("{count}M"),
            Self::Ticks(count) => format!("{count}T"),
            Self::Ranges(count) => format!("{count}R"),
        }
    }

    /// UI display code matching the interval dropdown labels (`1D`, `1W`, `1M`, `3M`, ...).
    pub fn display_code(self) -> String {
        match self {
            Self::D1 => String::from("1D"),
            Self::W1 => String::from("1W"),
            other => other.code(),
        }
    }

    /// Nominal duration of one bar in milliseconds, or `None` for trade-defined intervals.
    ///
    /// Calendar-month intervals use a 30-day nominal duration for ratio checks only; exact
    /// bucket boundaries come from [`Self::bucket_bounds`] / [`Self::bucket_bounds_with_session`].
    pub const fn duration_ms(self) -> Option<i64> {
        match self.nominal_seconds() {
            Some(seconds) => seconds.checked_mul(SECOND_MS),
            None => None,
        }
    }

    /// Start of the default UTC bucket that contains `time`.
    ///
    /// Fixed-duration intervals align to the Unix epoch; `W1` preserves the legacy Thursday
    /// epoch alignment (1970-01-01 was a Thursday) and `Months(n)` aligns to UTC calendar
    /// month multiples starting in January. Use [`Self::bucket_start_with_session`] for
    /// exchange session-aligned boundaries (for example Monday weeks or a local session open).
    pub fn bucket_start(self, time: i64) -> Option<i64> {
        self.bucket_bounds(time).map(|(start, _)| start)
    }

    /// Start and exclusive end of the default UTC bucket that contains `time`.
    pub fn bucket_bounds(self, time: i64) -> Option<(i64, i64)> {
        let duration = self.duration_ms()?;
        match self {
            Self::Months(count) => {
                let parts = utc_parts(time);
                let month_index = parts
                    .year
                    .checked_mul(12)?
                    .checked_add(i64::from(parts.month) - 1)?;
                let count_i64 = i64::from(count);
                let bucket_month = month_index.div_euclid(count_i64) * count_i64;
                let start = calendar_month_start_ms(bucket_month)?;
                let end = calendar_month_start_ms(bucket_month.checked_add(count_i64)?)?;
                Some((start, end))
            }
            _ => {
                let start = time.checked_sub(time.rem_euclid(duration))?;
                let end = start.checked_add(duration)?;
                Some((start, end))
            }
        }
    }

    /// Start of the exchange session-aligned bucket that contains `time`.
    ///
    /// Returns `None` for tick/range timeframes or when arithmetic would overflow `i64`.
    /// Session alignment applies the calendar's local session open minute, week start weekday
    /// and (for month multiples) Gregorian calendar month boundaries. For the default UTC
    /// calendar, weeks open on Monday and months on their first UTC day; sub-day and daily
    /// buckets stay epoch-aligned when the session opens at UTC midnight.
    pub fn bucket_start_with_session(self, time: i64, session: &SessionCalendar) -> Option<i64> {
        self.bucket_bounds_with_session(time, session)
            .map(|(start, _)| start)
    }

    /// Start and exclusive end of the exchange session-aligned bucket containing `time`.
    ///
    /// Returns `None` for tick/range timeframes or when arithmetic would overflow `i64`.
    /// Session alignment applies the calendar's local session open minute, week start weekday
    /// and (for month multiples) Gregorian calendar month boundaries. Sub-day buckets step in
    /// UTC elapsed time from the session open so DST gaps and overlaps never create missing,
    /// zero-width or future-dated buckets.
    pub fn bucket_bounds_with_session(
        self,
        time: i64,
        session: &SessionCalendar,
    ) -> Option<(i64, i64)> {
        let duration = self.duration_ms()?;
        let zone = session.zone();
        let offset_ms = i64::from(zone.offset_at(time)).checked_mul(SECOND_MS)?;
        let local_ms = time.checked_add(offset_ms)?;
        let local = zone.local_parts(time);
        let open_ms = session.open_ms_local();
        let local_day_ms =
            days_from_civil(local.year, local.month, local.day).checked_mul(DAY_MS)?;

        match self {
            Self::Months(count) => {
                let count_i64 = i64::from(count);
                let month_index = local
                    .year
                    .checked_mul(12)?
                    .checked_add(i64::from(local.month) - 1)?;
                let mut bucket_month = month_index.div_euclid(count_i64) * count_i64;
                let mut bounds = calendar_session_bounds(zone, bucket_month, count_i64, open_ms)?;
                if time < bounds.0 {
                    bucket_month = bucket_month.checked_sub(count_i64)?;
                    bounds = calendar_session_bounds(zone, bucket_month, count_i64, open_ms)?;
                }
                Some(bounds)
            }
            Self::W1 | Self::Days(7) | Self::Weeks(_) => {
                let weeks = match self {
                    Self::Weeks(count) => i64::from(count),
                    _ => 1,
                };
                let step_days = 7 * weeks;
                let local_days = local_ms.div_euclid(DAY_MS);
                let weekday_index = i64::from(local.weekday as u8);
                let days_since_week_start = (weekday_index - session.weekday_index()).rem_euclid(7);
                let mut start_days = local_days.checked_sub(days_since_week_start)?;
                // Anchor multi-week buckets to the first session week-start day at/after the
                // Unix epoch (day 4 = Monday 1970-01-05 for Monday weeks).
                let anchor = (session.weekday_index() - 3).rem_euclid(7);
                start_days =
                    align_days(start_days.checked_sub(anchor)?, weeks)?.checked_add(anchor)?;
                let mut bounds = day_session_bounds(zone, start_days, step_days, open_ms)?;
                if time < bounds.0 {
                    start_days = start_days.checked_sub(step_days)?;
                    bounds = day_session_bounds(zone, start_days, step_days, open_ms)?;
                }
                Some(bounds)
            }
            Self::D1 | Self::Days(_) => {
                let days = self.days_count().unwrap_or(1);
                let local_days = local_ms.div_euclid(DAY_MS);
                let mut start_days = align_days(local_days, days)?;
                let mut bounds = day_session_bounds(zone, start_days, days, open_ms)?;
                if time < bounds.0 {
                    start_days = start_days.checked_sub(days)?;
                    bounds = day_session_bounds(zone, start_days, days, open_ms)?;
                }
                Some(bounds)
            }
            _ => {
                // Step in UTC elapsed time from the active session open. During a DST spring
                // forward or fall back, local wall-clock hours are skipped or repeated, but
                // UTC elapsed buckets stay contiguous, positive-width and never in the future.
                let mut open_utc = local_boundary_to_utc(zone, local_day_ms.checked_add(open_ms)?)?;
                if time < open_utc {
                    open_utc = local_boundary_to_utc(
                        zone,
                        local_day_ms.checked_sub(DAY_MS)?.checked_add(open_ms)?,
                    )?;
                }
                if time < open_utc {
                    let start = time.checked_sub(time.rem_euclid(duration))?;
                    return Some((start, start.checked_add(duration)?));
                }
                let elapsed = time.checked_sub(open_utc)?;
                let start = open_utc.checked_add(elapsed.div_euclid(duration) * duration)?;
                let end = start.checked_add(duration)?;
                Some((start, end))
            }
        }
    }

    const fn days_count(self) -> Option<i64> {
        match self {
            Self::D1 | Self::Days(1) => Some(1),
            Self::Days(count) => Some(count as i64),
            _ => None,
        }
    }
}

fn calendar_session_bounds(
    zone: &TimeZone,
    bucket_month: i64,
    count: i64,
    open_ms: i64,
) -> Option<(i64, i64)> {
    let start_local = calendar_month_start_ms(bucket_month)?.checked_add(open_ms)?;
    let end_local =
        calendar_month_start_ms(bucket_month.checked_add(count)?)?.checked_add(open_ms)?;
    Some((
        local_boundary_to_utc(zone, start_local)?,
        local_boundary_to_utc(zone, end_local)?,
    ))
}

fn day_session_bounds(
    zone: &TimeZone,
    start_days: i64,
    span_days: i64,
    open_ms: i64,
) -> Option<(i64, i64)> {
    let start_local = start_days.checked_mul(DAY_MS)?.checked_add(open_ms)?;
    let end_local = start_days
        .checked_add(span_days)?
        .checked_mul(DAY_MS)?
        .checked_add(open_ms)?;
    Some((
        local_boundary_to_utc(zone, start_local)?,
        local_boundary_to_utc(zone, end_local)?,
    ))
}

const fn canonical_minutes(count: u32) -> Timeframe {
    match count {
        1 => Timeframe::M1,
        5 => Timeframe::M5,
        15 => Timeframe::M15,
        30 => Timeframe::M30,
        other => Timeframe::Minutes(other),
    }
}

const fn canonical_hours(count: u32) -> Timeframe {
    match count {
        1 => Timeframe::H1,
        4 => Timeframe::H4,
        other => Timeframe::Hours(other),
    }
}

const fn canonical_days(count: u32) -> Timeframe {
    match count {
        1 => Timeframe::D1,
        other => Timeframe::Days(other),
    }
}

/// Midnight UTC of day 1 of the calendar month with linear index `month_index`
/// (`year * 12 + (month - 1)`).
fn calendar_month_start_ms(month_index: i64) -> Option<i64> {
    let year = month_index.div_euclid(12);
    let month = u32::try_from(month_index.rem_euclid(12) + 1).ok()?;
    days_from_civil(year, month, 1).checked_mul(DAY_MS)
}

fn align_days(day: i64, count: i64) -> Option<i64> {
    Some(day.div_euclid(count) * count)
}

/// Earliest UTC instant (at minute precision) whose local wall-clock is at or after `local_ms`.
///
/// A linear minute scan over a +/-3 hour window around the offset-adjusted estimate lands on
/// the transition instant for DST spring-forward gaps and the first occurrence for fall-back
/// overlaps, never oscillating or returning a future-dated boundary.
fn local_boundary_to_utc(zone: &TimeZone, local_ms: i64) -> Option<i64> {
    let estimate =
        local_ms.checked_sub(i64::from(zone.offset_at(local_ms)).checked_mul(SECOND_MS)?)?;
    let mut candidate = estimate.checked_sub(3 * HOUR_MS)?;
    for _ in 0..(6 * 60) {
        let wall_offset = i64::from(zone.offset_at(candidate)).checked_mul(SECOND_MS)?;
        if candidate.checked_add(wall_offset)? >= local_ms {
            return Some(candidate);
        }
        candidate = candidate.checked_add(MINUTE_MS)?;
    }
    Some(estimate)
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
        // Uppercase day/week aliases (`1D`, `1W`) match the UI labels while lowercase
        // `1d`/`1w` remain canonical storage codes. Lowercase `m` always means minutes.
        match input {
            "1D" => return Ok(Self::D1),
            "1W" => return Ok(Self::W1),
            _ => {}
        }
        let Some((digits, suffix)) = input.split_at_checked(input.len().saturating_sub(1)) else {
            return Err(TimeframeParseError {
                input: input.to_owned(),
            });
        };
        if !digits.is_empty()
            && digits.len() <= 7
            && !(digits.len() > 1 && digits.starts_with('0'))
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(count) = digits.parse::<u32>()
        {
            let parsed = match suffix {
                "s" => Self::seconds(count),
                "m" => Self::minutes(count),
                "h" => Self::hours(count),
                "D" => Self::days(count),
                "W" => Self::weeks(count),
                "M" => Self::months(count),
                "T" => Self::ticks(count),
                "R" => Self::ranges(count),
                _ => None,
            };
            if let Some(timeframe) = parsed {
                return Ok(timeframe);
            }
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
            "unsupported timeframe '{}'; expected <N>s (1..=86400), <N>m (1..=10000), <N>h (1..=2400), <N>D (1..=36500), <N>W (1..=5214), <N>M (1..=120), <N>T or <N>R (1..=1000000)",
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
        let error = "2x".parse::<Timeframe>().expect_err("2x is unsupported");
        assert_eq!(error.input(), "2x");
        assert!(error.to_string().contains("unsupported timeframe '2x'"));
        assert!(error.to_string().contains("<N>R"));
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
        assert_eq!(Timeframe::Months(1).bucket_start(i64::MIN), None);
        assert_eq!(Timeframe::Seconds(1).bucket_bounds(i64::MAX), None);
    }

    #[test]
    fn unknown_session_timezone_and_open_minute_are_rejected() {
        assert!(SessionCalendar::new("Not/AZone", 0, Weekday::Monday).is_none());
        assert!(SessionCalendar::new("UTC", 1_440, Weekday::Monday).is_none());
        assert!(SessionCalendar::new("America/New_York", 570, Weekday::Monday).is_some());
    }
}
