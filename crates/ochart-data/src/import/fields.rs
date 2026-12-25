//! Column mapping, header detection and timestamp/number parsing for import.

use super::{ColumnMap, DetectedTimestampUnit, ImportError};

/// Canonical OHLCV fields in positional order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColumnField {
    Time,
    Open,
    High,
    Low,
    Close,
    Volume,
}

impl ColumnField {
    pub(crate) const ALL: [Self; 6] = [
        Self::Time,
        Self::Open,
        Self::High,
        Self::Low,
        Self::Close,
        Self::Volume,
    ];

    pub(crate) const fn canonical_name(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Open => "open",
            Self::High => "high",
            Self::Low => "low",
            Self::Close => "close",
            Self::Volume => "volume",
        }
    }

    pub(crate) const fn slot(self) -> usize {
        match self {
            Self::Time => 0,
            Self::Open => 1,
            Self::High => 2,
            Self::Low => 3,
            Self::Close => 4,
            Self::Volume => 5,
        }
    }

    fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Time => &[
                "time",
                "timestamp",
                "ts",
                "date",
                "datetime",
                "opentime",
                "opentimestamp",
                "starttime",
                "starttimestamp",
                "t",
                "epoch",
                "unix",
            ],
            Self::Open => &["open", "o", "openprice"],
            Self::High => &["high", "h", "highprice", "max"],
            Self::Low => &["low", "l", "lowprice", "min"],
            Self::Close => &["close", "c", "closeprice", "last", "lastprice", "price"],
            Self::Volume => &[
                "volume",
                "vol",
                "v",
                "basevolume",
                "baseassetvolume",
                "volumebase",
                "qty",
                "quantity",
            ],
        }
    }
}

/// Column indices for the six canonical fields, resolved against a header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnIndices {
    slots: [usize; 6],
}

impl ColumnIndices {
    pub(crate) const fn positional() -> Self {
        Self {
            slots: [0, 1, 2, 3, 4, 5],
        }
    }

    pub(crate) const fn get(&self, field: ColumnField) -> usize {
        self.slots[field.slot()]
    }
}

/// Why a header row could not be mapped to the canonical fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ColumnResolutionError {
    /// Fields with no matching column; carries the field and the name that was looked for.
    Missing(Vec<(ColumnField, String)>),
    /// One source column was assigned to more than one field.
    Duplicate(String),
}

impl ColumnResolutionError {
    pub(crate) fn into_import_error(self) -> ImportError {
        match self {
            Self::Missing(missing) => ImportError::MissingColumns {
                missing: missing.into_iter().map(|(_, name)| name).collect(),
            },
            Self::Duplicate(name) => ImportError::InvalidStructure(format!(
                "column mapping assigns column '{name}' to more than one field"
            )),
        }
    }

    pub(crate) fn first_missing_field(&self) -> Option<ColumnField> {
        match self {
            Self::Missing(missing) => missing.first().map(|(field, _)| *field),
            Self::Duplicate(_) => None,
        }
    }
}

/// Normalizes a column name: trimmed, lowercased and stripped of common separators.
pub(crate) fn normalize_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|character| {
            !matches!(
                character,
                ' ' | '_' | '-' | '.' | '/' | ':' | '\t' | '\r' | '\n'
            )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Resolves the six canonical fields against `headers`, using an explicit map when supplied or
/// common aliases otherwise.
pub(crate) fn resolve_columns(
    headers: &[String],
    map: Option<&ColumnMap>,
) -> Result<ColumnIndices, ColumnResolutionError> {
    let normalized: Vec<String> = headers
        .iter()
        .map(|header| normalize_name(header))
        .collect();
    match map {
        Some(map) => resolve_explicit(&normalized, map),
        None => resolve_aliases(&normalized),
    }
}

fn resolve_aliases(normalized: &[String]) -> Result<ColumnIndices, ColumnResolutionError> {
    let mut slots: [Option<usize>; 6] = [None; 6];
    for (index, name) in normalized.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        for field in ColumnField::ALL {
            if slots[field.slot()].is_some() {
                continue;
            }
            if field.aliases().contains(&name.as_str()) {
                slots[field.slot()] = Some(index);
                break;
            }
        }
    }
    collect_slots(slots, |field| field.canonical_name().to_owned())
}

fn resolve_explicit(
    normalized: &[String],
    map: &ColumnMap,
) -> Result<ColumnIndices, ColumnResolutionError> {
    let requested = [
        (ColumnField::Time, map.time.as_str()),
        (ColumnField::Open, map.open.as_str()),
        (ColumnField::High, map.high.as_str()),
        (ColumnField::Low, map.low.as_str()),
        (ColumnField::Close, map.close.as_str()),
        (ColumnField::Volume, map.volume.as_str()),
    ];
    let mut slots: [Option<usize>; 6] = [None; 6];
    let mut missing: Vec<(ColumnField, String)> = Vec::new();
    for (field, name) in requested {
        let wanted = normalize_name(name);
        let found = if wanted.is_empty() {
            None
        } else {
            normalized.iter().position(|header| *header == wanted)
        };
        match found {
            Some(index) => {
                let reused = ColumnField::ALL
                    .iter()
                    .any(|other| *other != field && slots[other.slot()] == Some(index));
                if reused {
                    return Err(ColumnResolutionError::Duplicate(name.to_owned()));
                }
                slots[field.slot()] = Some(index);
            }
            None => missing.push((field, name.to_owned())),
        }
    }
    if !missing.is_empty() {
        return Err(ColumnResolutionError::Missing(missing));
    }
    collect_slots(slots, |_| String::new())
}

fn collect_slots(
    slots: [Option<usize>; 6],
    missing_name: impl Fn(ColumnField) -> String,
) -> Result<ColumnIndices, ColumnResolutionError> {
    let mut resolved = [0usize; 6];
    let mut missing = Vec::new();
    for field in ColumnField::ALL {
        match slots[field.slot()] {
            Some(index) => resolved[field.slot()] = index,
            None => missing.push((field, missing_name(field))),
        }
    }
    if missing.is_empty() {
        Ok(ColumnIndices { slots: resolved })
    } else {
        Err(ColumnResolutionError::Missing(missing))
    }
}

/// Returns whether a record of raw field text looks like a header row rather than data.
///
/// A record is a header when it contains no numeric field and its first field is not an
/// ISO-8601 timestamp. Data rows always carry at least numeric OHLCV values.
pub(crate) fn is_header_record(fields: &[String]) -> bool {
    let Some(first) = fields.first() else {
        return false;
    };
    let any_numeric = fields
        .iter()
        .any(|field| !field.trim().is_empty() && field.trim().parse::<f64>().is_ok());
    if any_numeric {
        return false;
    }
    parse_iso8601_ms(first).is_none()
}

/// Parses a price or volume field. Non-finite spellings such as `NaN` parse as numbers here and
/// are rejected later by the bar validation with a specific reason.
pub(crate) fn parse_number(text: &str) -> Result<f64, ()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(());
    }
    trimmed.parse::<f64>().map_err(|_| ())
}

const MICROS_THRESHOLD: u128 = 100_000_000_000_000;
const MILLIS_THRESHOLD: u128 = 100_000_000_000;

fn numeric_timestamp_magnitude(text: &str) -> Option<u128> {
    if let Ok(value) = text.parse::<i64>() {
        return Some(i128::from(value).unsigned_abs());
    }
    let value = text.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(value.abs().round() as u128)
}

/// Auto-detects the timestamp unit from raw timestamp texts.
///
/// The first parseable sample decides between numeric epochs and ISO-8601 strings. For numeric
/// epochs the largest absolute magnitude selects the unit: at least `1e14` is treated as
/// microseconds, at least `1e11` as milliseconds, anything smaller as seconds. Returns `None`
/// when no sample parses as either form.
pub(crate) fn detect_timestamp_unit<'a>(
    texts: impl Iterator<Item = &'a str>,
) -> Option<DetectedTimestampUnit> {
    let mut first_is_numeric: Option<bool> = None;
    let mut max_magnitude: u128 = 0;
    for text in texts {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(magnitude) = numeric_timestamp_magnitude(trimmed) {
            if first_is_numeric.is_none() {
                first_is_numeric = Some(true);
            }
            if first_is_numeric == Some(true) && magnitude > max_magnitude {
                max_magnitude = magnitude;
            }
        } else if first_is_numeric.is_none() && parse_iso8601_ms(trimmed).is_some() {
            first_is_numeric = Some(false);
        }
    }
    match first_is_numeric? {
        false => Some(DetectedTimestampUnit::Iso8601),
        true if max_magnitude >= MICROS_THRESHOLD => Some(DetectedTimestampUnit::Micros),
        true if max_magnitude >= MILLIS_THRESHOLD => Some(DetectedTimestampUnit::Millis),
        true => Some(DetectedTimestampUnit::Seconds),
    }
}

/// Decodes a raw timestamp field into UTC epoch milliseconds using `unit`.
pub(crate) fn parse_timestamp(text: &str, unit: DetectedTimestampUnit) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if unit == DetectedTimestampUnit::Iso8601 {
        return parse_iso8601_ms(trimmed);
    }
    if let Ok(value) = trimmed.parse::<i64>() {
        return scale_integer_timestamp(value, unit);
    }
    let value = trimmed.parse::<f64>().ok()?;
    scale_float_timestamp(value, unit)
}

/// Scales an integer epoch value in `unit` to milliseconds (microseconds truncate).
pub(crate) fn scale_integer_timestamp(value: i64, unit: DetectedTimestampUnit) -> Option<i64> {
    match unit {
        DetectedTimestampUnit::Seconds => value.checked_mul(1_000),
        DetectedTimestampUnit::Millis => Some(value),
        DetectedTimestampUnit::Micros => Some(value / 1_000),
        DetectedTimestampUnit::Iso8601 => None,
    }
}

/// Scales a decimal epoch value in `unit` to milliseconds, rounding to the nearest millisecond.
pub(crate) fn scale_float_timestamp(value: f64, unit: DetectedTimestampUnit) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    let scaled = match unit {
        DetectedTimestampUnit::Seconds => value * 1_000.0,
        DetectedTimestampUnit::Millis => value,
        DetectedTimestampUnit::Micros => value / 1_000.0,
        DetectedTimestampUnit::Iso8601 => return None,
    };
    checked_f64_to_i64(scaled.round())
}

fn checked_f64_to_i64(value: f64) -> Option<i64> {
    // -2^63 is exactly representable as f64; 2^63 is the first value past i64::MAX.
    const MIN: f64 = -9_223_372_036_854_775_808.0;
    const MAX_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;
    if value.is_finite() && (MIN..MAX_EXCLUSIVE).contains(&value) {
        Some(value as i64)
    } else {
        None
    }
}

/// Parses an ISO-8601 date or date-time string into UTC epoch milliseconds.
///
/// Accepted forms: `YYYY-MM-DD`, optionally followed by `T`, `t` or a space and
/// `HH:MM`, `HH:MM:SS` or `HH:MM:SS.fff...`, optionally followed by `Z`, `z` or a numeric
/// offset `±HH:MM`, `±HHMM` or `±HH`. Values without an offset are treated as UTC.
/// Fractional digits beyond milliseconds are truncated.
pub(crate) fn parse_iso8601_ms(text: &str) -> Option<i64> {
    let bytes = text.trim().as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let year = i64::from(parse_digits(bytes, 0, 4)?);
    if bytes.get(4) != Some(&b'-') {
        return None;
    }
    let month = parse_digits(bytes, 5, 2)?;
    if bytes.get(7) != Some(&b'-') {
        return None;
    }
    let day = parse_digits(bytes, 8, 2)?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let mut index = 10usize;
    let Some(&separator) = bytes.get(index) else {
        return days_from_civil(year, month, day).checked_mul(86_400_000);
    };
    if separator != b'T' && separator != b't' && separator != b' ' {
        return None;
    }
    index += 1;
    let hour = parse_digits(bytes, index, 2)?;
    index += 2;
    if bytes.get(index) != Some(&b':') {
        return None;
    }
    index += 1;
    let minute = parse_digits(bytes, index, 2)?;
    index += 2;
    let mut second = 0u32;
    let mut millis = 0i64;
    if bytes.get(index) == Some(&b':') {
        index += 1;
        second = parse_digits(bytes, index, 2)?;
        index += 2;
        if bytes.get(index) == Some(&b'.') {
            index += 1;
            let mut digits = 0usize;
            let mut fraction = 0i64;
            let mut scale = 100i64;
            while let Some(&byte) = bytes.get(index) {
                if !byte.is_ascii_digit() {
                    break;
                }
                if digits < 3 {
                    fraction += i64::from(byte - b'0') * scale;
                    scale /= 10;
                }
                digits += 1;
                index += 1;
            }
            if digits == 0 {
                return None;
            }
            millis = fraction;
        }
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut offset_minutes = 0i64;
    match bytes.get(index).copied() {
        None => {}
        Some(b'Z') | Some(b'z') => index += 1,
        Some(sign) if sign == b'+' || sign == b'-' => {
            index += 1;
            let offset_hour = parse_digits(bytes, index, 2)?;
            index += 2;
            let mut offset_minute = 0u32;
            if bytes.get(index) == Some(&b':') {
                index += 1;
                offset_minute = parse_digits(bytes, index, 2)?;
                index += 2;
            } else if bytes.get(index).is_some_and(u8::is_ascii_digit) {
                offset_minute = parse_digits(bytes, index, 2)?;
                index += 2;
            }
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            offset_minutes = i64::from(offset_hour) * 60 + i64::from(offset_minute);
            if sign == b'-' {
                offset_minutes = -offset_minutes;
            }
        }
        Some(_) => return None,
    }
    if index != bytes.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let day_ms = days.checked_mul(86_400_000)?;
    let time_ms = i64::from(hour) * 3_600_000
        + i64::from(minute) * 60_000
        + i64::from(second) * 1_000
        + millis;
    day_ms
        .checked_add(time_ms)?
        .checked_sub(offset_minutes.checked_mul(60_000)?)
}

fn parse_digits(bytes: &[u8], start: usize, count: usize) -> Option<u32> {
    let mut value = 0u32;
    for offset in 0..count {
        let byte = *bytes.get(start.checked_add(offset)?)?;
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPOCH_2026: i64 = 1_767_225_600_000;

    fn headers(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn aliases_resolve_common_ohlcv_headers() {
        let resolved = resolve_columns(
            &headers(&["Date", "Open", "High", "Low", "Close", "Volume"]),
            None,
        )
        .expect("resolved");
        for field in ColumnField::ALL {
            assert_eq!(resolved.get(field), field.slot());
        }

        let resolved = resolve_columns(
            &headers(&["open_time", "o", "h", "l", "c", "v", "ignore"]),
            None,
        )
        .expect("resolved");
        assert_eq!(resolved.get(ColumnField::Time), 0);
        assert_eq!(resolved.get(ColumnField::Open), 1);
        assert_eq!(resolved.get(ColumnField::Volume), 5);

        let resolved = resolve_columns(
            &headers(&[
                "symbol",
                "Timestamp",
                "Open Price",
                "High Price",
                "Low Price",
                "Last Price",
                "Base Volume",
            ]),
            None,
        )
        .expect("resolved");
        assert_eq!(resolved.get(ColumnField::Time), 1);
        assert_eq!(resolved.get(ColumnField::Close), 5);
        assert_eq!(resolved.get(ColumnField::Volume), 6);
    }

    #[test]
    fn missing_columns_are_reported_by_name() {
        let error = resolve_columns(&headers(&["time", "open", "high", "low", "close"]), None)
            .expect_err("volume missing");
        assert_eq!(
            error,
            ColumnResolutionError::Missing(vec![(ColumnField::Volume, "volume".to_owned())])
        );
        let error = resolve_columns(&headers(&["foo", "bar"]), None).expect_err("nothing matches");
        match error {
            ColumnResolutionError::Missing(missing) => {
                assert_eq!(missing.len(), 6);
                assert_eq!(missing[0].0, ColumnField::Time);
            }
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn explicit_column_map_overrides_aliases() {
        let map = ColumnMap::new("when", "bid", "top", "bottom", "last", "size");
        let resolved = resolve_columns(
            &headers(&["When", "Bid", "Top", "Bottom", "Last", "Size", "Close"]),
            Some(&map),
        )
        .expect("resolved");
        assert_eq!(resolved.get(ColumnField::Time), 0);
        assert_eq!(resolved.get(ColumnField::Close), 4);
        assert_eq!(resolved.get(ColumnField::Volume), 5);

        // Column names normalize case and separators.
        let map = ColumnMap::new("Trade Time", "Open_Price", "HIGH", "low", "close", "vol");
        let resolved = resolve_columns(
            &headers(&["trade-time", "openprice", "high", "low", "close", "vol"]),
            Some(&map),
        )
        .expect("resolved");
        assert_eq!(resolved.get(ColumnField::Time), 0);
    }

    #[test]
    fn explicit_column_map_reports_missing_and_duplicate_columns() {
        let map = ColumnMap::new("when", "o", "h", "l", "c", "missing_col");
        let error = resolve_columns(&headers(&["when", "o", "h", "l", "c", "v"]), Some(&map))
            .expect_err("missing column");
        assert_eq!(
            error,
            ColumnResolutionError::Missing(vec![(ColumnField::Volume, "missing_col".to_owned())])
        );

        let map = ColumnMap::new("time", "price", "high", "low", "price", "volume");
        let error = resolve_columns(
            &headers(&["time", "price", "high", "low", "close", "volume"]),
            Some(&map),
        )
        .expect_err("duplicate column");
        assert_eq!(error, ColumnResolutionError::Duplicate("price".to_owned()));
    }

    #[test]
    fn header_detection_separates_names_from_data() {
        assert!(is_header_record(&headers(&[
            "time", "open", "high", "low", "close", "volume"
        ])));
        assert!(is_header_record(&headers(&[
            "Date", "Open", "High", "Low", "Close", "Vol"
        ])));
        assert!(is_header_record(&headers(&["Symbol", "Date", "Open"])));
        assert!(!is_header_record(&headers(&[
            "1700000000",
            "10",
            "11",
            "9",
            "10.5",
            "100"
        ])));
        assert!(!is_header_record(&headers(&[
            "2024-01-01",
            "10",
            "11",
            "9",
            "10.5",
            "100"
        ])));
        assert!(!is_header_record(&headers(&[
            "2024-01-01",
            "abc",
            "x",
            "y",
            "z",
            "w"
        ])));
        assert!(!is_header_record(&[]));
    }

    #[test]
    fn numeric_timestamps_convert_by_unit() {
        assert_eq!(
            parse_timestamp("1700000000", DetectedTimestampUnit::Seconds),
            Some(1_700_000_000_000)
        );
        assert_eq!(
            parse_timestamp("1700000000.5", DetectedTimestampUnit::Seconds),
            Some(1_700_000_000_500)
        );
        assert_eq!(
            parse_timestamp("1700000000123", DetectedTimestampUnit::Millis),
            Some(1_700_000_000_123)
        );
        assert_eq!(
            parse_timestamp("1700000000123456", DetectedTimestampUnit::Micros),
            Some(1_700_000_000_123)
        );
        assert_eq!(
            parse_timestamp("1700000000123.9", DetectedTimestampUnit::Millis),
            Some(1_700_000_000_124)
        );
        assert_eq!(
            parse_timestamp("-60", DetectedTimestampUnit::Seconds),
            Some(-60_000)
        );
        assert_eq!(
            parse_timestamp(" 1700000000 ", DetectedTimestampUnit::Seconds),
            Some(1_700_000_000_000)
        );
        assert_eq!(parse_timestamp("", DetectedTimestampUnit::Seconds), None);
        assert_eq!(parse_timestamp("abc", DetectedTimestampUnit::Seconds), None);
        assert_eq!(parse_timestamp("NaN", DetectedTimestampUnit::Seconds), None);
        assert_eq!(
            parse_timestamp("99999999999999999999", DetectedTimestampUnit::Seconds),
            None
        );
        assert_eq!(
            parse_timestamp("1e30", DetectedTimestampUnit::Seconds),
            None
        );
        assert_eq!(
            parse_timestamp("9223372036854775807", DetectedTimestampUnit::Millis),
            Some(i64::MAX)
        );
    }

    #[test]
    fn iso8601_dates_and_times_convert_to_utc_milliseconds() {
        assert_eq!(parse_iso8601_ms("1970-01-01"), Some(0));
        assert_eq!(parse_iso8601_ms("2026-01-01"), Some(EPOCH_2026));
        assert_eq!(parse_iso8601_ms("2026-01-01T00:00:00Z"), Some(EPOCH_2026));
        assert_eq!(
            parse_iso8601_ms("2026-01-01 12:30"),
            Some(EPOCH_2026 + 12 * 3_600_000 + 30 * 60_000)
        );
        assert_eq!(
            parse_iso8601_ms("2026-01-01T01:02:03.456Z"),
            Some(EPOCH_2026 + 3_600_000 + 2 * 60_000 + 3_456)
        );
        assert_eq!(
            parse_iso8601_ms("2026-01-01T01:02:03.4"),
            Some(EPOCH_2026 + 3_600_000 + 2 * 60_000 + 3_400)
        );
        assert_eq!(
            parse_iso8601_ms("2026-01-01T01:02:03.456789123Z"),
            Some(EPOCH_2026 + 3_600_000 + 2 * 60_000 + 3_456)
        );
        // Positive offsets subtract from UTC; negative offsets add.
        assert_eq!(
            parse_iso8601_ms("2026-01-01T02:00:00+02:00"),
            Some(EPOCH_2026)
        );
        assert_eq!(
            parse_iso8601_ms("2026-01-01T02:00:00+0200"),
            Some(EPOCH_2026)
        );
        assert_eq!(
            parse_iso8601_ms("2025-12-31T22:00:00-02:00"),
            Some(EPOCH_2026)
        );
        // Leap days and pre-epoch dates.
        assert_eq!(
            parse_iso8601_ms("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000)
        );
        assert_eq!(parse_iso8601_ms("1969-12-31"), Some(-86_400_000));
        assert_eq!(
            parse_iso8601_ms("2000-02-29T00:00:00Z"),
            Some(951_782_400_000)
        );
    }

    #[test]
    fn invalid_iso8601_strings_are_rejected() {
        for text in [
            "",
            "2026-1-01",
            "2026-13-01",
            "2026-00-01",
            "2026-02-29",
            "2023-02-29",
            "2026-04-31",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:60:00Z",
            "2026-01-01T00:00:60Z",
            "2026-01-01T00:00:00.",
            "2026-01-01T00:00:00+25:00",
            "2026-01-01T00:00:00Zx",
            "2026-01-01x",
            "2026-01-01T00:00:00+",
            "20260101",
            "abcd-ef-gh",
        ] {
            assert_eq!(
                parse_iso8601_ms(text),
                None,
                "expected rejection for {text:?}"
            );
        }
        // A trailing space is trimmed by design.
        assert!(parse_iso8601_ms(" 2026-01-01 ").is_some());
    }

    #[test]
    fn unit_auto_detection_uses_magnitude_and_format() {
        let detect = |samples: &[&str]| detect_timestamp_unit(samples.iter().copied());
        assert_eq!(
            detect(&["1700000000", "1700000060"]),
            Some(DetectedTimestampUnit::Seconds)
        );
        assert_eq!(
            detect(&["1700000000", "1700000060000"]),
            Some(DetectedTimestampUnit::Millis)
        );
        assert_eq!(
            detect(&["1700000000123", "1700000060123"]),
            Some(DetectedTimestampUnit::Millis)
        );
        assert_eq!(
            detect(&["1700000000123456", "1700000060123456"]),
            Some(DetectedTimestampUnit::Micros)
        );
        assert_eq!(
            detect(&["-1700000000123"]),
            Some(DetectedTimestampUnit::Millis)
        );
        assert_eq!(
            detect(&["2026-01-01T00:00:00Z", "2026-01-01T00:01:00Z"]),
            Some(DetectedTimestampUnit::Iso8601)
        );
        assert_eq!(
            detect(&["bad", "2026-01-01", "1700000000"]),
            Some(DetectedTimestampUnit::Iso8601)
        );
        assert_eq!(
            detect(&["bad", "1700000000", "2026-01-01"]),
            Some(DetectedTimestampUnit::Seconds)
        );
        assert_eq!(detect(&["bad", "worse", ""]), None);
        assert_eq!(detect(&[]), None);
    }

    #[test]
    fn number_parsing_trims_and_rejects_garbage() {
        assert_eq!(parse_number(" 10.5 "), Ok(10.5));
        assert_eq!(parse_number("1e3"), Ok(1000.0));
        assert_eq!(parse_number("-2"), Ok(-2.0));
        assert_eq!(parse_number(""), Err(()));
        assert_eq!(parse_number("abc"), Err(()));
        assert_eq!(parse_number("1,234.5"), Err(()));
        assert!(parse_number("NaN").expect("parses").is_nan());
    }
}
