//! Civil time: proleptic Gregorian calendar math, IANA TZif v2 parsing and bundled timezones.
//!
//! All stored timestamps stay UTC epoch milliseconds; timezones are a view-only concern. The
//! module is std-only and never touches the operating system: bundled zones live under
//! `crates/ochart-core/tzdata/` (public-domain IANA tzdata, see the README there) and are parsed
//! lazily by our own TZif reader.
//!
//! # Pattern language
//!
//! [`DateTime::format`] and [`TimeZone::format`] expand a small strftime-style pattern:
//!
//! | Token  | Meaning                              | Example        |
//! |--------|--------------------------------------|----------------|
//! | `%Y`   | year, zero padded to four digits     | `2026`         |
//! | `%y`   | two-digit year                       | `26`           |
//! | `%m`   | month `01`-`12`                      | `03`           |
//! | `%d`   | day `01`-`31`                        | `08`           |
//! | `%H`   | hour `00`-`23`                       | `14`           |
//! | `%M`   | minute `00`-`59`                     | `05`           |
//! | `%S`   | second `00`-`59`                     | `09`           |
//! | `%f`   | milliseconds `000`-`999`             | `042`          |
//! | `%a`   | short weekday `Mon`-`Sun`            | `Sun`          |
//! | `%A`   | full weekday `Monday`-`Sunday`       | `Sunday`       |
//! | `%b`   | short month `Jan`-`Dec`              | `Mar`          |
//! | `%B`   | full month `January`-`December`      | `March`        |
//! | `%z`   | numeric offset `+HHMM` (zone only)   | `-0400`        |
//! | `%:z`  | numeric offset `+HH:MM` (zone only)  | `-04:00`       |
//! | `%Z`   | zone abbreviation (zone only)        | `EDT`          |
//! | `%%`   | literal percent sign                 | `%`            |
//!
//! `%z`, `%:z` and `%Z` expand to nothing when the pattern is applied to a bare [`DateTime`]
//! without timezone context. Unknown tokens are copied verbatim.

use std::fmt;
use std::fmt::Write as _;
use std::sync::OnceLock;

/// Seconds in one UTC day.
const SECONDS_PER_DAY: i64 = 86_400;
/// Milliseconds in one UTC day.
const MS_PER_DAY: i64 = 86_400_000;
/// Civil epoch offset: 1970-01-01 is 719468 days after 0000-03-01.
const CIVIL_EPOCH_OFFSET_DAYS: i64 = 719_468;

/// Day of week in the proleptic Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weekday {
    /// Monday.
    Monday,
    /// Tuesday.
    Tuesday,
    /// Wednesday.
    Wednesday,
    /// Thursday.
    Thursday,
    /// Friday.
    Friday,
    /// Saturday.
    Saturday,
    /// Sunday.
    Sunday,
}

impl Weekday {
    /// All weekdays starting with Monday.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// Three-letter English abbreviation (`"Mon"` .. `"Sun"`).
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::Monday => "Mon",
            Self::Tuesday => "Tue",
            Self::Wednesday => "Wed",
            Self::Thursday => "Thu",
            Self::Friday => "Fri",
            Self::Saturday => "Sat",
            Self::Sunday => "Sun",
        }
    }

    /// Full English name (`"Monday"` .. `"Sunday"`).
    pub const fn long_name(self) -> &'static str {
        match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        }
    }

    /// Weekday of the civil day `days` days after 1970-01-01 (which was a Thursday).
    pub const fn from_days(days: i64) -> Self {
        // Monday = 0 .. Sunday = 6; 1970-01-01 is Thursday = 3.
        let index = (days + 3).rem_euclid(7);
        match index {
            0 => Self::Monday,
            1 => Self::Tuesday,
            2 => Self::Wednesday,
            3 => Self::Thursday,
            4 => Self::Friday,
            5 => Self::Saturday,
            _ => Self::Sunday,
        }
    }
}

/// Broken-down local or UTC calendar and wall-clock fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DateTime {
    /// Proleptic Gregorian year.
    pub year: i64,
    /// Month `1..=12`.
    pub month: u32,
    /// Day of month `1..=31`.
    pub day: u32,
    /// Hour `0..=23`.
    pub hour: u32,
    /// Minute `0..=59`.
    pub minute: u32,
    /// Second `0..=59`.
    pub second: u32,
    /// Millisecond `0..=999`.
    pub millisecond: u32,
    /// Day of week derived from the civil date.
    pub weekday: Weekday,
}

impl DateTime {
    /// Expands a pattern from the [module documentation](self) using this date and time.
    pub fn format(&self, pattern: &str) -> String {
        format_datetime(self, pattern)
    }
}

const WEEKDAY_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WEEKDAY_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTH_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// True when `year` is a leap year in the proleptic Gregorian calendar.
pub const fn is_leap_year(year: i64) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

/// Number of days in `month` (`1..=12`) of `year`; invalid months return 0.
pub const fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian civil date.
///
/// Uses Howard Hinnant's civil-calendar algorithm; valid for the full signed range of years
/// where the day count fits in `i64`. Month values outside `1..=12` are normalized by the
/// algorithm's arithmetic, so callers should pass valid calendar dates.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400; // [0, 399]
    let month_prime = (i64::from(month) + 9) % 12; // March = 0 .. February = 11
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - CIVIL_EPOCH_OFFSET_DAYS
}

/// Inverse of [`days_from_civil`]: returns `(year, month, day)` for a day count.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + CIVIL_EPOCH_OFFSET_DAYS;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097; // [0, 146096]
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

/// Weekday of the civil day `days` days after 1970-01-01.
pub const fn weekday_from_days(days: i64) -> Weekday {
    Weekday::from_days(days)
}

/// Splits UTC epoch milliseconds into UTC calendar and wall-clock fields.
///
/// Negative timestamps (before 1970-01-01) floor toward the preceding day and second.
pub fn utc_parts(utc_ms: i64) -> DateTime {
    let days = utc_ms.div_euclid(MS_PER_DAY);
    let ms_of_day = utc_ms.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let second_of_day = ms_of_day / 1000;
    DateTime {
        year,
        month,
        day,
        hour: (second_of_day / 3600) as u32,
        minute: (second_of_day % 3600 / 60) as u32,
        second: (second_of_day % 60) as u32,
        millisecond: (ms_of_day % 1000) as u32,
        weekday: Weekday::from_days(days),
    }
}

/// Formats calendar parts using the [pattern language](self).
///
/// Zone tokens (`%z`, `%:z`, `%Z`) produce no output because a bare [`DateTime`] carries no
/// timezone context; use [`TimeZone::format`] for zone-aware formatting.
pub fn format_datetime(parts: &DateTime, pattern: &str) -> String {
    format_parts(parts, None, None, pattern)
}

fn format_parts(
    parts: &DateTime,
    offset_seconds: Option<i32>,
    abbreviation: Option<&str>,
    pattern: &str,
) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars();
    let weekday_short = WEEKDAY_SHORT[parts.weekday as usize];
    let weekday_long = WEEKDAY_LONG[parts.weekday as usize];
    let month_short = MONTH_SHORT[(parts.month.clamp(1, 12) - 1) as usize];
    let month_long = MONTH_LONG[(parts.month.clamp(1, 12) - 1) as usize];
    while let Some(character) = chars.next() {
        if character != '%' {
            out.push(character);
            continue;
        }
        match chars.next() {
            None => out.push('%'),
            Some('%') => out.push('%'),
            Some('Y') => {
                let _ = write!(out, "{:04}", parts.year);
            }
            Some('y') => {
                let _ = write!(out, "{:02}", parts.year.rem_euclid(100));
            }
            Some('m') => {
                let _ = write!(out, "{:02}", parts.month);
            }
            Some('d') => {
                let _ = write!(out, "{:02}", parts.day);
            }
            Some('H') => {
                let _ = write!(out, "{:02}", parts.hour);
            }
            Some('M') => {
                let _ = write!(out, "{:02}", parts.minute);
            }
            Some('S') => {
                let _ = write!(out, "{:02}", parts.second);
            }
            Some('f') => {
                let _ = write!(out, "{:03}", parts.millisecond);
            }
            Some('a') => out.push_str(weekday_short),
            Some('A') => out.push_str(weekday_long),
            Some('b') => out.push_str(month_short),
            Some('B') => out.push_str(month_long),
            Some('Z') => {
                if let Some(abbreviation) = abbreviation {
                    out.push_str(abbreviation);
                }
            }
            Some(':') => {
                let mut lookahead = chars.clone();
                if lookahead.next() == Some('z') {
                    chars = lookahead;
                    if let Some(offset) = offset_seconds {
                        push_offset(&mut out, offset, true);
                    }
                } else {
                    out.push_str("%:");
                }
            }
            Some('z') => {
                if let Some(offset) = offset_seconds {
                    push_offset(&mut out, offset, false);
                }
            }
            Some(other) => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

fn push_offset(out: &mut String, offset_seconds: i32, colon: bool) {
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let magnitude = offset_seconds.unsigned_abs();
    let hours = magnitude / 3600;
    let minutes = magnitude % 3600 / 60;
    if colon {
        let _ = write!(out, "{sign}{hours:02}:{minutes:02}");
    } else {
        let _ = write!(out, "{sign}{hours:02}{minutes:02}");
    }
}

/// A single local time type from a TZif file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalTimeType {
    offset_seconds: i32,
    is_dst: bool,
    abbreviation: String,
}

/// Errors returned while parsing a TZif timezone description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeZoneError {
    /// The data was shorter than the 44-byte TZif header.
    TooShort,
    /// The magic bytes were not `"TZif"`.
    BadMagic,
    /// The version byte was neither `0x00` nor `'2'`, `'3'`, `'4'`.
    UnsupportedVersion(u8),
    /// A count or offset field overflowed or exceeded the file size.
    InvalidLayout,
    /// A TZif block declared zero local time types.
    NoTypes,
    /// A transition referenced a local time type outside the type table.
    InvalidTypeIndex,
    /// A local time type referenced an abbreviation outside the abbreviation table.
    InvalidAbbreviation,
    /// The abbreviation table was not NUL terminated.
    UnterminatedAbbreviation,
}

impl fmt::Display for TimeZoneError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => formatter.write_str("TZif data is shorter than the 44-byte header"),
            Self::BadMagic => formatter.write_str("TZif data does not start with \"TZif\""),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported TZif version byte {version:#04x}")
            }
            Self::InvalidLayout => formatter.write_str("TZif counts exceed the available data"),
            Self::NoTypes => formatter.write_str("TZif file contains no local time types"),
            Self::InvalidTypeIndex => {
                formatter.write_str("TZif transition references a missing local time type")
            }
            Self::InvalidAbbreviation => {
                formatter.write_str("TZif local time type references a missing abbreviation")
            }
            Self::UnterminatedAbbreviation => {
                formatter.write_str("TZif abbreviation table is not NUL terminated")
            }
        }
    }
}

impl std::error::Error for TimeZoneError {}

#[derive(Debug, Clone)]
struct TzHeader {
    version: u8,
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn read_u32_be(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_be(bytes: &[u8], at: usize) -> Option<i32> {
    let slice = bytes.get(at..at + 4)?;
    Some(i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i64_be(bytes: &[u8], at: usize) -> Option<i64> {
    let slice = bytes.get(at..at + 8)?;
    Some(i64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn parse_header(bytes: &[u8]) -> Result<TzHeader, TimeZoneError> {
    if bytes.len() < 44 {
        return Err(TimeZoneError::TooShort);
    }
    if &bytes[0..4] != b"TZif" {
        return Err(TimeZoneError::BadMagic);
    }
    let version = bytes[4];
    if version != 0 && !(b'2'..=b'4').contains(&version) {
        return Err(TimeZoneError::UnsupportedVersion(version));
    }
    let count = |offset: usize| -> Result<usize, TimeZoneError> {
        let value = read_u32_be(bytes, offset).ok_or(TimeZoneError::InvalidLayout)?;
        usize::try_from(value).map_err(|_| TimeZoneError::InvalidLayout)
    };
    Ok(TzHeader {
        version,
        isutcnt: count(20)?,
        isstdcnt: count(24)?,
        leapcnt: count(28)?,
        timecnt: count(32)?,
        typecnt: count(36)?,
        charcnt: count(40)?,
    })
}

/// Size in bytes of one data block described by `header` for the given time width.
fn block_len(header: &TzHeader, time_width: usize, is_64: bool) -> Result<usize, TimeZoneError> {
    let checked = |a: usize, b: usize| -> Result<usize, TimeZoneError> {
        a.checked_mul(b).ok_or(TimeZoneError::InvalidLayout)
    };
    let times = checked(header.timecnt, time_width)?;
    let indices = header.timecnt;
    let types = checked(header.typecnt, 6)?;
    let chars = header.charcnt;
    let leaps = checked(header.leapcnt, if is_64 { 12 } else { 8 })?;
    let std = header.isstdcnt;
    let ut = header.isutcnt;
    [times, indices, types, chars, leaps, std, ut]
        .into_iter()
        .try_fold(0usize, |total, part| {
            total.checked_add(part).ok_or(TimeZoneError::InvalidLayout)
        })
}

#[derive(Debug, Clone)]
struct ParsedBlock {
    transitions: Vec<i64>,
    type_indices: Vec<u8>,
    types: Vec<LocalTimeType>,
}

fn parse_block(
    bytes: &[u8],
    header: &TzHeader,
    time_width: usize,
) -> Result<ParsedBlock, TimeZoneError> {
    let len = block_len(header, time_width, time_width == 8)?;
    if bytes.len() < 44 + len {
        return Err(TimeZoneError::InvalidLayout);
    }
    if header.typecnt == 0 {
        return Err(TimeZoneError::NoTypes);
    }
    if header.typecnt > 256 {
        return Err(TimeZoneError::InvalidLayout);
    }
    let mut cursor = 44usize;
    let mut transitions = Vec::with_capacity(header.timecnt);
    for _ in 0..header.timecnt {
        let time = if time_width == 8 {
            read_i64_be(bytes, cursor).ok_or(TimeZoneError::InvalidLayout)?
        } else {
            i64::from(read_i32_be(bytes, cursor).ok_or(TimeZoneError::InvalidLayout)?)
        };
        cursor += time_width;
        transitions.push(time);
    }
    let type_indices = bytes[cursor..cursor + header.timecnt].to_vec();
    cursor += header.timecnt;
    for &index in &type_indices {
        if usize::from(index) >= header.typecnt {
            return Err(TimeZoneError::InvalidTypeIndex);
        }
    }
    // Transition times must be strictly ascending for binary search.
    if transitions.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(TimeZoneError::InvalidLayout);
    }

    let type_bytes = &bytes[cursor..cursor + header.typecnt * 6];
    cursor += header.typecnt * 6;
    let abbreviations = &bytes[cursor..cursor + header.charcnt];

    let mut types = Vec::with_capacity(header.typecnt);
    for type_index in 0..header.typecnt {
        let record = &type_bytes[type_index * 6..type_index * 6 + 6];
        let offset_seconds = read_i32_be(record, 0).ok_or(TimeZoneError::InvalidLayout)?;
        let is_dst = record[4] != 0;
        let designation = usize::from(record[5]);
        if designation >= abbreviations.len() {
            return Err(TimeZoneError::InvalidAbbreviation);
        }
        let tail = &abbreviations[designation..];
        let end = tail
            .iter()
            .position(|&byte| byte == 0)
            .ok_or(TimeZoneError::UnterminatedAbbreviation)?;
        let abbreviation = String::from_utf8_lossy(&tail[..end]).into_owned();
        types.push(LocalTimeType {
            offset_seconds,
            is_dst,
            abbreviation,
        });
    }
    Ok(ParsedBlock {
        transitions,
        type_indices,
        types,
    })
}

/// POSIX TZ rule date selector.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PosixRule {
    /// `Mm.w.d`: month, week (1..=5, 5 = last), weekday (0 = Sunday).
    MonthWeekDay { month: u32, week: u32, day: u32 },
    /// `Jn`: one-based day of year ignoring February 29.
    JulianNoLeap { day: u32 },
    /// `n`: zero-based day of year counting February 29.
    JulianZero { day: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PosixRuleSpec {
    rule: PosixRule,
    time_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PosixDst {
    abbreviation: String,
    offset_seconds: i32,
    rules: Option<(PosixRuleSpec, PosixRuleSpec)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PosixTz {
    std_abbreviation: String,
    std_offset_seconds: i32,
    dst: Option<PosixDst>,
}

struct PosixParser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> PosixParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            position: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }

    fn parse_name(&mut self) -> Option<String> {
        if self.peek() == Some(b'<') {
            self.position += 1;
            let start = self.position;
            while let Some(byte) = self.peek() {
                if byte == b'>' {
                    let name = std::str::from_utf8(&self.bytes[start..self.position]).ok()?;
                    self.position += 1;
                    if name.is_empty() {
                        return None;
                    }
                    return Some(name.to_owned());
                }
                if !byte.is_ascii_alphanumeric() && byte != b'+' && byte != b'-' {
                    return None;
                }
                self.position += 1;
            }
            None
        } else {
            let start = self.position;
            while let Some(byte) = self.peek() {
                if byte.is_ascii_alphabetic() {
                    self.position += 1;
                } else {
                    break;
                }
            }
            if self.position == start {
                return None;
            }
            let name = std::str::from_utf8(&self.bytes[start..self.position]).ok()?;
            Some(name.to_owned())
        }
    }

    fn parse_number(&mut self, max_digits: usize) -> Option<i64> {
        let mut value: i64 = 0;
        let mut digits = 0usize;
        while digits < max_digits {
            let Some(byte) = self.peek() else { break };
            if !byte.is_ascii_digit() {
                break;
            }
            value = value * 10 + i64::from(byte - b'0');
            self.position += 1;
            digits += 1;
        }
        if digits == 0 { None } else { Some(value) }
    }

    /// Parses `[+-]hh[:mm[:ss]]` returning signed seconds as written in the TZ string.
    fn parse_offset(&mut self) -> Option<i64> {
        let negative = match self.peek() {
            Some(b'+') => {
                self.position += 1;
                false
            }
            Some(b'-') => {
                self.position += 1;
                true
            }
            _ => false,
        };
        let hours = self.parse_number(3)?;
        if hours > 167 {
            return None;
        }
        let mut seconds = hours * 3600;
        if self.peek() == Some(b':') {
            self.position += 1;
            let minutes = self.parse_number(2)?;
            if minutes > 59 {
                return None;
            }
            seconds += minutes * 60;
            if self.peek() == Some(b':') {
                self.position += 1;
                let secs = self.parse_number(2)?;
                if secs > 59 {
                    return None;
                }
                seconds += secs;
            }
        }
        Some(if negative { -seconds } else { seconds })
    }

    fn parse_rule(&mut self) -> Option<PosixRuleSpec> {
        let rule = match self.next()? {
            b'M' => {
                let month = self.parse_number(2)?;
                if self.next()? != b'.' {
                    return None;
                }
                let week = self.parse_number(1)?;
                if self.next()? != b'.' {
                    return None;
                }
                let day = self.parse_number(1)?;
                if !(1..=12).contains(&month) || !(1..=5).contains(&week) || day > 6 {
                    return None;
                }
                PosixRule::MonthWeekDay {
                    month: month as u32,
                    week: week as u32,
                    day: day as u32,
                }
            }
            b'J' => {
                let day = self.parse_number(3)?;
                if !(1..=365).contains(&day) {
                    return None;
                }
                PosixRule::JulianNoLeap { day: day as u32 }
            }
            first if first.is_ascii_digit() => {
                self.position -= 1;
                let day = self.parse_number(3)?;
                if day > 365 {
                    return None;
                }
                PosixRule::JulianZero { day: day as u32 }
            }
            _ => return None,
        };
        let time_seconds = if self.peek() == Some(b'/') {
            self.position += 1;
            let seconds = self.parse_offset()?;
            if seconds.abs() > 7 * 86_400 {
                return None;
            }
            seconds
        } else {
            2 * 3600
        };
        Some(PosixRuleSpec { rule, time_seconds })
    }

    fn parse(mut self) -> Option<PosixTz> {
        let std_abbreviation = self.parse_name()?;
        let std_offset_seconds = i32::try_from(-self.parse_offset()?).ok()?;
        if self.position >= self.bytes.len() {
            return Some(PosixTz {
                std_abbreviation,
                std_offset_seconds,
                dst: None,
            });
        }
        let dst_abbreviation = self.parse_name()?;
        let dst_offset_seconds = match self.peek() {
            Some(byte) if byte != b',' => {
                let parsed = self.parse_offset()?;
                i32::try_from(-parsed).ok()?
            }
            _ => std_offset_seconds.checked_add(3600)?,
        };
        let rules = if self.peek() == Some(b',') {
            self.position += 1;
            let start = self.parse_rule()?;
            if self.next()? != b',' {
                return None;
            }
            let end = self.parse_rule()?;
            Some((start, end))
        } else {
            None
        };
        if self.position != self.bytes.len() {
            return None;
        }
        Some(PosixTz {
            std_abbreviation,
            std_offset_seconds,
            dst: Some(PosixDst {
                abbreviation: dst_abbreviation,
                offset_seconds: dst_offset_seconds,
                rules,
            }),
        })
    }
}

fn rule_local_day(year: i64, rule: &PosixRule) -> i64 {
    match *rule {
        PosixRule::MonthWeekDay { month, week, day } => {
            let first = days_from_civil(year, month, 1);
            let first_weekday = (first + 4).rem_euclid(7); // 0 = Sunday
            let offset = (i64::from(day) - first_weekday).rem_euclid(7);
            let mut day_of_month = 1 + offset + i64::from(week - 1) * 7;
            let month_length = i64::from(days_in_month(year, month));
            if day_of_month > month_length {
                day_of_month -= 7;
            }
            days_from_civil(year, month, day_of_month as u32)
        }
        PosixRule::JulianNoLeap { day } => {
            let leap_adjust = i64::from(is_leap_year(year) && day >= 60);
            days_from_civil(year, 1, 1) + i64::from(day) - 1 + leap_adjust
        }
        PosixRule::JulianZero { day } => days_from_civil(year, 1, 1) + i64::from(day),
    }
}

impl PosixTz {
    fn parse(text: &str) -> Option<Self> {
        PosixParser::new(text).parse()
    }

    fn lookup(&self, utc_seconds: i64) -> (i32, &str) {
        let Some(dst) = &self.dst else {
            return (self.std_offset_seconds, &self.std_abbreviation);
        };
        let Some((start, end)) = &dst.rules else {
            return (dst.offset_seconds, &dst.abbreviation);
        };
        let local_days = utc_seconds
            .saturating_add(i64::from(self.std_offset_seconds))
            .div_euclid(SECONDS_PER_DAY);
        let (year, _, _) = civil_from_days(local_days);
        let start_utc = rule_local_day(year, &start.rule)
            .saturating_mul(SECONDS_PER_DAY)
            .saturating_add(start.time_seconds)
            .saturating_sub(i64::from(self.std_offset_seconds));
        let end_utc = rule_local_day(year, &end.rule)
            .saturating_mul(SECONDS_PER_DAY)
            .saturating_add(end.time_seconds)
            .saturating_sub(i64::from(dst.offset_seconds));
        let in_dst = if start_utc < end_utc {
            utc_seconds >= start_utc && utc_seconds < end_utc
        } else {
            // Southern hemisphere: DST spans the new year boundary.
            utc_seconds >= start_utc || utc_seconds < end_utc
        };
        if in_dst {
            (dst.offset_seconds, &dst.abbreviation)
        } else {
            (self.std_offset_seconds, &self.std_abbreviation)
        }
    }
}

/// A parsed IANA timezone (TZif v1/v2/v3/v4) with optional POSIX TZ footer rules.
///
/// The timezone maps UTC epoch milliseconds to local offsets and wall-clock parts. It is
/// immutable and cheap to share by reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeZone {
    transitions: Vec<i64>,
    type_indices: Vec<u8>,
    types: Vec<LocalTimeType>,
    initial_type: usize,
    posix: Option<PosixTz>,
}

impl TimeZone {
    /// Parses TZif bytes (version 1, 2, 3 or 4).
    ///
    /// Version 2+ files use the 64-bit second block and honor the POSIX TZ footer for instants
    /// after the last explicit transition. Leap-second records are skipped because OChart
    /// timestamps follow POSIX time. An unparseable footer is ignored (the explicit transition
    /// table still applies).
    pub fn from_tzif(bytes: &[u8]) -> Result<Self, TimeZoneError> {
        let header = parse_header(bytes)?;
        let (block_bytes, block_header, time_width) = if header.version == 0 {
            (bytes, header, 4usize)
        } else {
            let first_len = block_len(&header, 4, false)?;
            let second_start = 44usize
                .checked_add(first_len)
                .ok_or(TimeZoneError::InvalidLayout)?;
            if bytes.len() < second_start + 44 {
                return Err(TimeZoneError::InvalidLayout);
            }
            let second_slice = &bytes[second_start..];
            let second_header = parse_header(second_slice)?;
            if second_header.version == 0 {
                return Err(TimeZoneError::InvalidLayout);
            }
            (second_slice, second_header, 8usize)
        };
        let second_len = block_len(&block_header, time_width, time_width == 8)?;
        let block = parse_block(block_bytes, &block_header, time_width)?;
        let mut posix = None;
        if time_width == 8 {
            let footer_offset = 44usize
                .checked_add(second_len)
                .ok_or(TimeZoneError::InvalidLayout)?;
            if let Some(rest) = block_bytes.get(footer_offset..)
                && let Some(footer) = parse_footer(rest)
            {
                posix = PosixTz::parse(footer);
            }
        }
        let types = block.types;
        let initial_type = if let Some(&first_index) = block.type_indices.first() {
            if types[usize::from(first_index)].is_dst {
                types
                    .iter()
                    .position(|time_type| !time_type.is_dst)
                    .unwrap_or(0)
            } else {
                0
            }
        } else {
            types
                .iter()
                .position(|time_type| !time_type.is_dst)
                .unwrap_or(0)
        };
        Ok(Self {
            transitions: block.transitions,
            type_indices: block.type_indices,
            types,
            initial_type,
            posix,
        })
    }

    /// Returns a bundled IANA timezone by its canonical name, for example `"America/New_York"`.
    ///
    /// Bundled zones are parsed lazily once per process. See [`TimeZone::available`] for the
    /// supported names.
    pub fn bundled(name: &str) -> Option<&'static TimeZone> {
        let index = AVAILABLE_ZONES.iter().position(|&zone| zone == name)?;
        Some(BUNDLED_ZONES[index].get_or_init(|| {
            // The bundled TZif bytes are fixed at compile time; a parse failure is an internal
            // invariant violation caught by the unit tests.
            TimeZone::from_tzif(TZDATA[index]).unwrap_or_else(|_| TimeZone {
                transitions: Vec::new(),
                type_indices: Vec::new(),
                types: vec![LocalTimeType {
                    offset_seconds: 0,
                    is_dst: false,
                    abbreviation: String::from("UTC"),
                }],
                initial_type: 0,
                posix: None,
            })
        }))
    }

    /// Returns the bundled UTC timezone.
    pub fn utc() -> &'static TimeZone {
        BUNDLED_ZONES[0]
            .get_or_init(|| TimeZone::from_tzif(TZDATA[0]).unwrap_or_else(|_| utc_fallback()))
    }

    /// Canonical names of all bundled timezones.
    pub const fn available() -> &'static [&'static str] {
        &AVAILABLE_ZONES
    }

    /// UTC offset in seconds east of UTC at the instant `utc_ms`.
    ///
    /// For example `-18_000` in New York during EST and `+19_800` in Kolkata.
    pub fn offset_at(&self, utc_ms: i64) -> i32 {
        let utc_seconds = utc_ms.div_euclid(1000);
        self.lookup(utc_seconds).0
    }

    /// Timezone abbreviation (for example `"EST"` or `"EDT"`) at the instant `utc_ms`.
    pub fn abbreviation_at(&self, utc_ms: i64) -> &str {
        let utc_seconds = utc_ms.div_euclid(1000);
        self.lookup(utc_seconds).1
    }

    /// Converts UTC epoch milliseconds to local wall-clock parts in this timezone.
    pub fn local_parts(&self, utc_ms: i64) -> DateTime {
        let utc_seconds = utc_ms.div_euclid(1000);
        let offset = self.lookup(utc_seconds).0;
        let local_ms = utc_ms.saturating_add(i64::from(offset) * 1000);
        let days = local_ms.div_euclid(MS_PER_DAY);
        let ms_of_day = local_ms.rem_euclid(MS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let second_of_day = ms_of_day / 1000;
        DateTime {
            year,
            month,
            day,
            hour: (second_of_day / 3600) as u32,
            minute: (second_of_day % 3600 / 60) as u32,
            second: (second_of_day % 60) as u32,
            millisecond: (ms_of_day % 1000) as u32,
            weekday: Weekday::from_days(days),
        }
    }

    /// Formats `utc_ms` in this timezone using the [pattern language](self), including `%z`,
    /// `%:z` and `%Z`.
    pub fn format(&self, utc_ms: i64, pattern: &str) -> String {
        let utc_seconds = utc_ms.div_euclid(1000);
        let (offset, abbreviation) = self.lookup(utc_seconds);
        let local_ms = utc_ms.saturating_add(i64::from(offset) * 1000);
        let days = local_ms.div_euclid(MS_PER_DAY);
        let ms_of_day = local_ms.rem_euclid(MS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let second_of_day = ms_of_day / 1000;
        let parts = DateTime {
            year,
            month,
            day,
            hour: (second_of_day / 3600) as u32,
            minute: (second_of_day % 3600 / 60) as u32,
            second: (second_of_day % 60) as u32,
            millisecond: (ms_of_day % 1000) as u32,
            weekday: Weekday::from_days(days),
        };
        format_parts(&parts, Some(offset), Some(abbreviation), pattern)
    }

    fn lookup(&self, utc_seconds: i64) -> (i32, &str) {
        if let Some(index) = self.explicit_type_at(utc_seconds) {
            let time_type = &self.types[index];
            return (time_type.offset_seconds, &time_type.abbreviation);
        }
        if let Some(posix) = &self.posix {
            return posix.lookup(utc_seconds);
        }
        let fallback = self
            .types
            .get(self.initial_type)
            .or_else(|| self.types.first());
        match fallback {
            Some(time_type) => (time_type.offset_seconds, &time_type.abbreviation),
            None => (0, "UTC"),
        }
    }

    fn explicit_type_at(&self, utc_seconds: i64) -> Option<usize> {
        let first = *self.transitions.first()?;
        let last = *self.transitions.last()?;
        if utc_seconds >= last && self.posix.is_some() {
            return None;
        }
        if utc_seconds < first {
            return Some(self.initial_type);
        }
        let index = self.transitions.partition_point(|&t| t <= utc_seconds);
        // index >= 1 because utc_seconds >= first.
        let transition = index.checked_sub(1)?;
        self.type_indices
            .get(transition)
            .map(|&value| usize::from(value))
    }
}

fn utc_fallback() -> TimeZone {
    TimeZone {
        transitions: Vec::new(),
        type_indices: Vec::new(),
        types: vec![LocalTimeType {
            offset_seconds: 0,
            is_dst: false,
            abbreviation: String::from("UTC"),
        }],
        initial_type: 0,
        posix: None,
    }
}

fn parse_footer(bytes: &[u8]) -> Option<&str> {
    let bytes = bytes.strip_prefix(b"\n")?;
    let end = bytes.iter().position(|&byte| byte == b'\n')?;
    std::str::from_utf8(&bytes[..end]).ok()
}

/// Canonical names of the bundled zones in `crates/ochart-core/tzdata`.
const AVAILABLE_ZONES: [&str; 10] = [
    "UTC",
    "America/New_York",
    "America/Chicago",
    "America/Los_Angeles",
    "Europe/London",
    "Europe/Berlin",
    "Asia/Tokyo",
    "Asia/Shanghai",
    "Asia/Kolkata",
    "Australia/Sydney",
];

static BUNDLED_ZONES: [OnceLock<TimeZone>; 10] = [const { OnceLock::new() }; 10];

static TZDATA: [&[u8]; 10] = [
    include_bytes!("../tzdata/UTC"),
    include_bytes!("../tzdata/America/New_York"),
    include_bytes!("../tzdata/America/Chicago"),
    include_bytes!("../tzdata/America/Los_Angeles"),
    include_bytes!("../tzdata/Europe/London"),
    include_bytes!("../tzdata/Europe/Berlin"),
    include_bytes!("../tzdata/Asia/Tokyo"),
    include_bytes!("../tzdata/Asia/Shanghai"),
    include_bytes!("../tzdata/Asia/Kolkata"),
    include_bytes!("../tzdata/Australia/Sydney"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn utc_ms(year: i64, month: u32, day: u32, hour: i64, minute: i64, second: i64) -> i64 {
        (days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second) * 1000
    }

    #[test]
    fn civil_conversions_round_trip_across_eras() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(days_from_civil(1, 1, 1), -719_162);
        assert_eq!(civil_from_days(-719_162), (1, 1, 1));
        assert_eq!(days_from_civil(2026, 12, 26), 20_813);
        for days in (-800_000..=800_000).step_by(9_973) {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days, "days={days}");
            assert!((1..=12).contains(&month));
            assert!((1..=days_in_month(year, month)).contains(&day));
        }
    }

    #[test]
    fn leap_years_and_month_lengths() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2026));
        assert!(is_leap_year(0));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 4), 30);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(days_in_month(2026, 13), 0);
    }

    #[test]
    fn weekdays_match_known_dates() {
        assert_eq!(Weekday::from_days(0), Weekday::Thursday);
        assert_eq!(weekday_from_days(-1), Weekday::Wednesday);
        assert_eq!(
            weekday_from_days(days_from_civil(2026, 12, 25)),
            Weekday::Friday
        );
        assert_eq!(
            weekday_from_days(days_from_civil(2026, 12, 26)),
            Weekday::Saturday
        );
        assert_eq!(Weekday::Saturday.short_name(), "Sat");
        assert_eq!(Weekday::Sunday.long_name(), "Sunday");
        assert_eq!(Weekday::ALL.len(), 7);
        for (index, weekday) in Weekday::ALL.into_iter().enumerate() {
            assert_eq!(weekday.short_name().len(), 3);
            let days = -3 + index as i64; // -3 is Monday 1969-12-29
            assert_eq!(Weekday::from_days(days), weekday);
        }
    }

    #[test]
    fn utc_parts_handle_negative_epoch_milliseconds() {
        let parts = utc_parts(-1);
        assert_eq!((parts.year, parts.month, parts.day), (1969, 12, 31));
        assert_eq!(
            (parts.hour, parts.minute, parts.second, parts.millisecond),
            (23, 59, 59, 999)
        );
        assert_eq!(parts.weekday, Weekday::Wednesday);
        let parts = utc_parts(0);
        assert_eq!((parts.year, parts.month, parts.day), (1970, 1, 1));
        assert_eq!(parts.weekday, Weekday::Thursday);
        let parts = utc_parts(utc_ms(2026, 3, 8, 14, 5, 9) + 42);
        assert_eq!((parts.year, parts.month, parts.day), (2026, 3, 8));
        assert_eq!(
            (parts.hour, parts.minute, parts.second, parts.millisecond),
            (14, 5, 9, 42)
        );
        assert_eq!(parts.weekday, Weekday::Sunday);
        let before = utc_parts(-86_400_001);
        assert_eq!((before.year, before.month, before.day), (1969, 12, 30));
        assert_eq!((before.hour, before.minute), (23, 59));
    }

    #[test]
    fn format_tokens_expand_and_unknown_tokens_pass_through() {
        let parts = utc_parts(utc_ms(2026, 3, 8, 9, 5, 7) + 42);
        assert_eq!(
            parts.format("%Y-%m-%d %H:%M:%S.%f"),
            "2026-03-08 09:05:07.042"
        );
        assert_eq!(parts.format("%a %A %b %B %y"), "Sun Sunday Mar March 26");
        assert_eq!(parts.format("100%% %q %"), "100% %q %");
        assert_eq!(parts.format("%z|%:z|%Z"), "||");
        assert_eq!(parts.format(""), "");
    }

    #[test]
    fn new_york_dst_transitions_are_exact() {
        let ny = TimeZone::bundled("America/New_York").expect("bundled");
        let before = utc_ms(2026, 3, 8, 6, 59, 59);
        assert_eq!(ny.offset_at(before), -5 * 3600);
        assert_eq!(ny.abbreviation_at(before), "EST");
        let parts = ny.local_parts(before);
        assert_eq!((parts.hour, parts.minute, parts.second), (1, 59, 59));
        assert_eq!(parts.weekday, Weekday::Sunday);
        let after = before + 1000;
        assert_eq!(ny.offset_at(after), -4 * 3600);
        assert_eq!(ny.abbreviation_at(after), "EDT");
        let parts = ny.local_parts(after);
        assert_eq!((parts.hour, parts.minute), (3, 0));
        let before = utc_ms(2026, 11, 1, 5, 59, 59);
        assert_eq!(ny.offset_at(before), -4 * 3600);
        let after = before + 1000;
        assert_eq!(ny.offset_at(after), -5 * 3600);
        let parts = ny.local_parts(after);
        assert_eq!((parts.hour, parts.minute), (1, 0));
        assert_eq!(parts.weekday, Weekday::Sunday);
        assert_eq!(
            ny.format(after, "%Y-%m-%d %H:%M %Z %z %:z"),
            "2026-11-01 01:00 EST -0500 -05:00"
        );
    }

    #[test]
    fn london_and_berlin_transitions_match_iana_rules() {
        let london = TimeZone::bundled("Europe/London").expect("bundled");
        let switch = utc_ms(2026, 3, 29, 1, 0, 0);
        assert_eq!(london.offset_at(switch - 1), 0);
        assert_eq!(london.abbreviation_at(switch - 1), "GMT");
        assert_eq!(london.offset_at(switch), 3600);
        assert_eq!(london.abbreviation_at(switch), "BST");
        assert_eq!(london.local_parts(switch - 1).hour, 0);
        assert_eq!(london.local_parts(switch).hour, 2);

        let berlin = TimeZone::bundled("Europe/Berlin").expect("bundled");
        let switch = utc_ms(2026, 10, 25, 1, 0, 0);
        assert_eq!(berlin.offset_at(switch - 1), 7200);
        assert_eq!(berlin.offset_at(switch), 3600);
        let parts = berlin.local_parts(switch);
        assert_eq!((parts.hour, parts.minute), (2, 0));
    }

    #[test]
    fn sydney_southern_hemisphere_dst_switches_in_april_and_october() {
        let sydney = TimeZone::bundled("Australia/Sydney").expect("bundled");
        let end = utc_ms(2026, 4, 4, 16, 0, 0);
        assert_eq!(sydney.offset_at(end - 1), 11 * 3600);
        assert_eq!(sydney.offset_at(end), 10 * 3600);
        assert_eq!(sydney.local_parts(end).hour, 2);
        let start = utc_ms(2026, 10, 3, 16, 0, 0);
        assert_eq!(sydney.offset_at(start - 1), 10 * 3600);
        assert_eq!(sydney.offset_at(start), 11 * 3600);
        assert_eq!(sydney.local_parts(start).hour, 3);
        assert_eq!(sydney.offset_at(utc_ms(2026, 1, 15, 0, 0, 0)), 11 * 3600);
    }

    #[test]
    fn asian_zones_have_stable_offsets() {
        let tokyo = TimeZone::bundled("Asia/Tokyo").expect("bundled");
        let shanghai = TimeZone::bundled("Asia/Shanghai").expect("bundled");
        let kolkata = TimeZone::bundled("Asia/Kolkata").expect("bundled");
        let instant = utc_ms(2026, 7, 1, 18, 30, 0);
        assert_eq!(tokyo.offset_at(instant), 9 * 3600);
        assert_eq!(shanghai.offset_at(instant), 8 * 3600);
        assert_eq!(kolkata.offset_at(instant), 19_800);
        assert_eq!(kolkata.abbreviation_at(instant), "IST");
        let parts = kolkata.local_parts(instant);
        assert_eq!((parts.year, parts.month, parts.day), (2026, 7, 2));
        assert_eq!((parts.hour, parts.minute), (0, 0));
        assert_eq!(
            kolkata.format(instant, "%Y-%m-%d %H:%M %z %Z"),
            "2026-07-02 00:00 +0530 IST"
        );
        assert_eq!(tokyo.local_parts(instant).hour, 3);
    }

    #[test]
    fn all_bundled_zones_parse_and_reject_garbage() {
        assert_eq!(TimeZone::available(), AVAILABLE_ZONES);
        for name in AVAILABLE_ZONES {
            assert!(TimeZone::bundled(name).is_some(), "missing zone {name}");
        }
        assert!(TimeZone::bundled("Mars/Olympus").is_none());
        assert_eq!(TimeZone::from_tzif(&[]), Err(TimeZoneError::TooShort));
        assert_eq!(
            TimeZone::from_tzif(&[0u8; 64]),
            Err(TimeZoneError::BadMagic)
        );
        let mut bad_version = TZDATA[0].to_vec();
        bad_version[4] = b'9';
        assert_eq!(
            TimeZone::from_tzif(&bad_version),
            Err(TimeZoneError::UnsupportedVersion(b'9'))
        );
        let truncated = &TZDATA[1][..TZDATA[1].len() / 2];
        assert_eq!(
            TimeZone::from_tzif(truncated),
            Err(TimeZoneError::InvalidLayout)
        );
    }

    #[test]
    fn utc_zone_and_negative_timestamps_work_in_every_zone() {
        let utc = TimeZone::utc();
        assert_eq!(utc.offset_at(0), 0);
        assert_eq!(utc.offset_at(i64::MIN / 2), 0);
        assert_eq!(utc.offset_at(i64::MAX / 2), 0);
        assert_eq!(utc.abbreviation_at(-86_400_000), "UTC");
        let instant = -2_208_988_800_000i64; // 1900-01-01T00:00:00Z
        assert_eq!(utc.format(instant, "%Y-%m-%d %a"), "1900-01-01 Mon");
        let ny = TimeZone::bundled("America/New_York").expect("bundled");
        // Before the first TZif transition New York uses LMT, not EST.
        assert_eq!(ny.local_parts(instant).year, 1899);
        assert!(ny.offset_at(instant) < 0);
        let parts = ny.local_parts(-43_200_000);
        assert_eq!((parts.year, parts.month, parts.day), (1969, 12, 31));
        assert_eq!((parts.hour, parts.minute), (7, 0));
        assert_eq!(parts.weekday, Weekday::Wednesday);
        let far = utc_ms(2400, 7, 1, 12, 0, 0);
        assert_eq!(ny.offset_at(far), -4 * 3600);
        assert_eq!(ny.format(far, "%Y-%m-%d %H:%M %Z"), "2400-07-01 08:00 EDT");
        let winter = utc_ms(2400, 1, 15, 12, 0, 0);
        assert_eq!(ny.offset_at(winter), -5 * 3600);
        let _ = ny.local_parts(i64::MIN);
        let _ = ny.local_parts(i64::MAX);
        let _ = ny.offset_at(i64::MAX);
        let _ = ny.offset_at(i64::MIN);
    }

    #[test]
    fn posix_rule_evaluation_matches_footer_semantics() {
        let est5edt = PosixTz::parse("EST5EDT,M3.2.0,M11.1.0").expect("valid rule");
        let start = utc_ms(2026, 3, 8, 7, 0, 0).div_euclid(1000);
        assert_eq!(est5edt.lookup(start - 1), (-5 * 3600, "EST"));
        assert_eq!(est5edt.lookup(start), (-4 * 3600, "EDT"));
        let end = utc_ms(2026, 11, 1, 6, 0, 0).div_euclid(1000);
        assert_eq!(est5edt.lookup(end - 1), (-4 * 3600, "EDT"));
        assert_eq!(est5edt.lookup(end), (-5 * 3600, "EST"));

        let fixed = PosixTz::parse("UTC0").expect("valid fixed rule");
        assert_eq!(fixed.lookup(0), (0, "UTC"));
        let half_hour = PosixTz::parse("IST-5:30").expect("valid half-hour rule");
        assert_eq!(half_hour.lookup(0), (19_800, "IST"));
        let angle = PosixTz::parse("<+0330>-3:30").expect("angle bracket name");
        assert_eq!(angle.lookup(0), (12_600, "+0330"));
        let with_time = PosixTz::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").expect("time suffix");
        let end = utc_ms(2026, 4, 4, 16, 0, 0).div_euclid(1000);
        assert_eq!(with_time.lookup(end - 1), (11 * 3600, "AEDT"));
        assert_eq!(with_time.lookup(end), (10 * 3600, "AEST"));
        assert!(PosixTz::parse("").is_none());
        assert!(PosixTz::parse("EST5EDT,M13.2.0,M11.1.0").is_none());
        assert!(PosixTz::parse("EST").is_none());
        assert!(PosixTz::parse("EST5EDT,M3.2.0").is_none());
    }

    #[test]
    fn tzif_version_1_32_bit_blocks_are_parsed() {
        // Minimal version-1 TZif: type 0 = EST (-5h, standard), type 1 = EDT (-4h, DST), two
        // 32-bit transitions (spring forward, fall back) and no footer.
        let spring = utc_ms(2026, 3, 8, 7, 0, 0).div_euclid(1000);
        let fall = utc_ms(2026, 11, 1, 6, 0, 0).div_euclid(1000);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"TZif");
        bytes.push(0);
        bytes.extend_from_slice(&[0u8; 15]);
        for value in [0u32, 0, 0, 2, 2, 8] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        for transition in [spring, fall] {
            bytes.extend_from_slice(&(transition as i32).to_be_bytes());
        }
        bytes.extend_from_slice(&[1u8, 0u8]);
        bytes.extend_from_slice(&(-18_000i32).to_be_bytes());
        bytes.push(0);
        bytes.push(0);
        bytes.extend_from_slice(&(-14_400i32).to_be_bytes());
        bytes.push(1);
        bytes.push(4);
        bytes.extend_from_slice(b"EST\0EDT\0");

        let zone = TimeZone::from_tzif(&bytes).expect("v1 TZif parses");
        assert!(zone.posix.is_none());
        assert_eq!(zone.transitions.len(), 2);
        let spring_ms = spring * 1000;
        let fall_ms = fall * 1000;
        // First transition is into a DST type: before it the first non-DST type (EST) applies.
        assert_eq!(zone.offset_at(0), -18_000);
        assert_eq!(zone.offset_at(spring_ms - 1000), -18_000);
        assert_eq!(zone.abbreviation_at(spring_ms - 1000), "EST");
        assert_eq!(zone.offset_at(spring_ms), -14_400);
        assert_eq!(zone.abbreviation_at(spring_ms), "EDT");
        assert_eq!(zone.local_parts(spring_ms).hour, 3);
        assert_eq!(zone.offset_at(fall_ms - 1000), -14_400);
        assert_eq!(zone.offset_at(fall_ms), -18_000);
        assert_eq!(zone.abbreviation_at(fall_ms), "EST");
        // Without a POSIX footer the last type stays in effect after the final transition.
        assert_eq!(zone.offset_at(utc_ms(2400, 7, 1, 12, 0, 0)), -18_000);
        assert_eq!(
            zone.format(spring_ms, "%Y-%m-%d %H:%M %Z"),
            "2026-03-08 03:00 EDT"
        );
        // Truncated v1 data is rejected without panicking.
        assert_eq!(
            TimeZone::from_tzif(&bytes[..bytes.len() - 1]),
            Err(TimeZoneError::InvalidLayout)
        );
    }
}
