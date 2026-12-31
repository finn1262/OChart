//! Shared payload parsing, timestamp conversion and bar-update helpers.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::symbol::CanonicalSymbol;
use ochart_core::{
    BarUpdate, ClosedBar, FormingBar, SeriesKey, SessionCalendar, Time, Timeframe, VolumeUnit,
};
use ochart_data::{AggregationError, can_aggregate, try_aggregate_with_forming_and_session};
use ochart_sdk::AdapterError;
use serde_json::{Map, Value};

/// Maximum accepted history response or request body size in bytes (4 MiB).
///
/// Venue history pages are at most a few thousand candles; capping the parsed document
/// keeps malformed or hostile responses from causing unbounded allocation.
pub const MAX_HISTORY_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Maximum accepted live WebSocket text message size in bytes (1 MiB).
pub const MAX_LIVE_MESSAGE_BYTES: usize = 1024 * 1024;

/// Whether a venue payload marks a candle as completed or still forming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarStatus {
    /// Completed candle.
    Closed,
    /// Still-forming candle.
    Forming,
}

/// One parsed venue candle before conversion into OChart bar types.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawBar {
    /// UTC epoch milliseconds of the candle open time.
    pub time: Time,
    /// Open price.
    pub open: f64,
    /// High price.
    pub high: f64,
    /// Low price.
    pub low: f64,
    /// Close price.
    pub close: f64,
    /// Volume in base-asset units after normalisation.
    pub volume: f64,
    /// Whether the venue marked this candle completed or forming.
    pub status: BarStatus,
}
impl RawBar {
    /// Validates OHLCV values using the core bar invariants.
    pub fn new(
        time: Time,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
        status: BarStatus,
    ) -> Result<Self, AdapterError> {
        ClosedBar::new(time, open, high, low, close, volume)
            .map_err(|error| AdapterError::new(format!("invalid bar at {time}: {error}")))?;
        Ok(Self {
            time,
            open,
            high,
            low,
            close,
            volume,
            status,
        })
    }

    /// Converts this candle to a validated closed bar.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when OHLCV invariants fail.
    pub fn to_closed(self) -> Result<ClosedBar, AdapterError> {
        ClosedBar::new(
            self.time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| AdapterError::new(format!("invalid closed bar at {}: {error}", self.time)))
    }

    /// Converts this candle to a validated forming bar.
    ///
    /// # Errors
    ///
    /// Returns an adapter error when OHLCV invariants fail.
    pub fn to_forming(self) -> Result<FormingBar, AdapterError> {
        FormingBar::new(
            self.time,
            self.open,
            self.high,
            self.low,
            self.close,
            self.volume,
        )
        .map_err(|error| {
            AdapterError::new(format!("invalid forming bar at {}: {error}", self.time))
        })
    }
}

/// Current UTC epoch time in milliseconds, clamped to the i64 range on overflow.
pub(crate) fn now_ms() -> Time {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

pub(crate) fn adapter_error(adapter: &str, message: impl AsRef<str>) -> AdapterError {
    AdapterError::new(format!("{adapter}: {}", message.as_ref()))
}

pub(crate) fn parse_json_value(
    body: &[u8],
    adapter: &str,
    context: &str,
) -> Result<Value, AdapterError> {
    parse_json_limited(body, adapter, context, MAX_HISTORY_BODY_BYTES)
}

/// Parses a JSON payload with an explicit maximum accepted body size in bytes.
///
/// Used by instrument-list discovery, whose venue payloads have their own documented size
/// caps (for example Binance exchangeInfo is about 18.3 MB, above the 4 MiB history cap).
pub(crate) fn parse_json_limited(
    body: &[u8],
    adapter: &str,
    context: &str,
    max_bytes: usize,
) -> Result<Value, AdapterError> {
    if body.is_empty() {
        return Err(adapter_error(adapter, format!("{context}: empty payload")));
    }
    if body.len() > max_bytes {
        return Err(adapter_error(
            adapter,
            format!(
                "{context}: payload of {} bytes exceeds the {max_bytes} byte limit",
                body.len()
            ),
        ));
    }
    serde_json::from_slice(body)
        .map_err(|error| adapter_error(adapter, format!("{context}: malformed JSON: {error}")))
}

pub(crate) fn parse_json_text(
    message: &str,
    adapter: &str,
    context: &str,
) -> Result<Value, AdapterError> {
    if message.trim().is_empty() {
        return Err(adapter_error(adapter, format!("{context}: empty message")));
    }
    if message.len() > MAX_LIVE_MESSAGE_BYTES {
        return Err(adapter_error(
            adapter,
            format!(
                "{context}: message of {} bytes exceeds the {MAX_LIVE_MESSAGE_BYTES} byte limit",
                message.len()
            ),
        ));
    }
    serde_json::from_str(message)
        .map_err(|error| adapter_error(adapter, format!("{context}: malformed JSON: {error}")))
}

pub(crate) fn as_object<'a>(
    value: &'a Value,
    adapter: &str,
    context: &str,
) -> Result<&'a Map<String, Value>, AdapterError> {
    value
        .as_object()
        .ok_or_else(|| adapter_error(adapter, format!("{context}: expected a JSON object")))
}

pub(crate) fn as_array<'a>(
    value: &'a Value,
    adapter: &str,
    context: &str,
) -> Result<&'a Vec<Value>, AdapterError> {
    value
        .as_array()
        .ok_or_else(|| adapter_error(adapter, format!("{context}: expected a JSON array")))
}

pub(crate) fn field<'a>(
    object: &'a Map<String, Value>,
    name: &str,
    adapter: &str,
    context: &str,
) -> Result<&'a Value, AdapterError> {
    object
        .get(name)
        .ok_or_else(|| adapter_error(adapter, format!("{context}: missing field '{name}'")))
}

pub(crate) fn value_str<'a>(
    value: &'a Value,
    adapter: &str,
    context: &str,
) -> Result<&'a str, AdapterError> {
    value.as_str().ok_or_else(|| {
        adapter_error(
            adapter,
            format!("{context}: expected a string, got {value}"),
        )
    })
}

pub(crate) fn value_bool(
    value: &Value,
    adapter: &str,
    context: &str,
) -> Result<bool, AdapterError> {
    value.as_bool().ok_or_else(|| {
        adapter_error(
            adapter,
            format!("{context}: expected a boolean, got {value}"),
        )
    })
}

pub(crate) fn value_i64(value: &Value, adapter: &str, context: &str) -> Result<i64, AdapterError> {
    match value {
        Value::Number(number) => number.as_i64().ok_or_else(|| {
            adapter_error(
                adapter,
                format!("{context}: expected an integer, got {value}"),
            )
        }),
        Value::String(text) => text.trim().parse::<i64>().map_err(|_| {
            adapter_error(
                adapter,
                format!("{context}: expected an integer, got '{text}'"),
            )
        }),
        other => Err(adapter_error(
            adapter,
            format!("{context}: expected an integer, got {other}"),
        )),
    }
}

pub(crate) fn value_f64(value: &Value, adapter: &str, context: &str) -> Result<f64, AdapterError> {
    let number = match value {
        Value::Number(number) => number
            .as_f64()
            .ok_or_else(|| adapter_error(adapter, format!("{context}: number is out of range")))?,
        Value::String(text) => text.trim().parse::<f64>().map_err(|_| {
            adapter_error(
                adapter,
                format!("{context}: expected a number, got '{text}'"),
            )
        })?,
        other => {
            return Err(adapter_error(
                adapter,
                format!("{context}: expected a number, got {other}"),
            ));
        }
    };
    if !number.is_finite() {
        return Err(adapter_error(
            adapter,
            format!("{context}: number must be finite"),
        ));
    }
    Ok(number)
}

pub(crate) fn seconds_to_ms(
    seconds: i64,
    adapter: &str,
    context: &str,
) -> Result<Time, AdapterError> {
    seconds.checked_mul(1_000).ok_or_else(|| {
        adapter_error(
            adapter,
            format!("{context}: timestamp overflows milliseconds"),
        )
    })
}

/// Builds a validated core trade from already-parsed venue fields.
pub(crate) fn trade_from_values(
    adapter: &str,
    time: Time,
    price: f64,
    quantity: f64,
    side: Option<ochart_core::TradeSide>,
    id: Option<String>,
) -> Result<ochart_core::Trade, AdapterError> {
    ochart_core::Trade::new(time, price, quantity, side, id)
        .map_err(|error| adapter_error(adapter, format!("invalid trade: {error}")))
}

pub(crate) fn raw_bar_from_fields(
    time: Time,
    values: [f64; 5],
    status: BarStatus,
    adapter: &str,
    context: &str,
) -> Result<RawBar, AdapterError> {
    let [open, high, low, close, volume] = values;
    RawBar::new(time, open, high, low, close, volume, status)
        .map_err(|error| adapter_error(adapter, format!("{context}: {}", error.message())))
}

/// Sorts bars by timestamp and resolves duplicate timestamps deterministically.
///
/// A closed occurrence always wins over a forming occurrence at the same timestamp. Two
/// occurrences with the same status keep the later one in payload order.
pub(crate) fn normalize_raw_bars(bars: Vec<RawBar>) -> Vec<RawBar> {
    let mut ordered = bars;
    ordered.sort_by_key(|bar| bar.time);
    let mut by_time: BTreeMap<Time, RawBar> = BTreeMap::new();
    for bar in ordered {
        match by_time.get(&bar.time) {
            Some(existing)
                if existing.status == BarStatus::Closed && bar.status == BarStatus::Forming => {}
            _ => {
                by_time.insert(bar.time, bar);
            }
        }
    }
    by_time.into_values().collect()
}

/// Human-readable label for a venue's reported volume unit, for UI tooltips and legends.
pub fn volume_unit_label(unit: VolumeUnit) -> &'static str {
    unit.label()
}

/// Human-readable volume label for one canonical instrument, including contract size when
/// the venue reports volume in contracts.
pub fn volume_label(symbol: &CanonicalSymbol) -> String {
    match (symbol.volume_unit(), symbol.contract_size()) {
        (VolumeUnit::Contracts, Some(size)) => {
            if symbol.base().is_empty() {
                format!("Contracts ({size} per contract)")
            } else {
                format!("Contracts ({size} {} per contract)", symbol.base())
            }
        }
        (unit, _) => unit.label().to_owned(),
    }
}

/// Normalises a venue-reported volume into base-asset units.
///
/// [`VolumeUnit::Contracts`] volume is multiplied by `contract_size` when present. Base-asset
/// and quote-asset volumes are passed through unchanged; quote-asset volume conversion needs
/// trade price and is not performed here. OHLCV validation stays in [`RawBar`] so adapters
/// never duplicate those checks.
///
/// # Errors
///
/// Returns an adapter error for non-finite or negative volume, missing or invalid
/// `contract_size` on contract volume, or a non-finite product.
pub fn normalize_volume(
    raw_volume: f64,
    volume_unit: VolumeUnit,
    contract_size: Option<f64>,
    adapter: &str,
    context: &str,
) -> Result<f64, AdapterError> {
    if !raw_volume.is_finite() || raw_volume < 0.0 {
        return Err(adapter_error(
            adapter,
            format!("{context}: volume must be finite and non-negative"),
        ));
    }
    match volume_unit {
        VolumeUnit::BaseAsset | VolumeUnit::QuoteAsset => Ok(raw_volume),
        VolumeUnit::Contracts => {
            let size = contract_size.ok_or_else(|| {
                adapter_error(
                    adapter,
                    format!("{context}: contract volume requires a positive contract_size"),
                )
            })?;
            if !size.is_finite() || size <= 0.0 {
                return Err(adapter_error(
                    adapter,
                    format!("{context}: contract_size must be finite and positive"),
                ));
            }
            let converted = raw_volume * size;
            if !converted.is_finite() {
                return Err(adapter_error(
                    adapter,
                    format!("{context}: normalised volume overflows"),
                ));
            }
            Ok(converted)
        }
    }
}

/// Normalises contract volume on raw bars and converts them to target-timeframe updates.
///
/// Adapters with instrument metadata call this instead of [`updates_from_base`]; the latter
/// keeps its signature for legacy spot callers. All OHLCV invariants are enforced once by
/// [`RawBar::new`] on the normalised volume.
///
/// # Errors
///
/// Returns an adapter error for invalid or unnormalisable volume, invalid OHLCV values or
/// unsupported aggregation.
pub fn updates_from_base_for(
    series: &SeriesKey,
    canonical: Option<&CanonicalSymbol>,
    base_tf: Timeframe,
    target_tf: Timeframe,
    bars: Vec<RawBar>,
    adapter: &str,
) -> Result<Vec<BarUpdate>, AdapterError> {
    updates_from_base_for_with_session(
        series,
        canonical,
        base_tf,
        target_tf,
        bars,
        adapter,
        SessionCalendar::utc(),
    )
}

/// Session-aligned form of [`updates_from_base_for`] used by adapters whose exchange session
/// boundaries differ from epoch UTC buckets.
///
/// # Errors
///
/// Returns an adapter error for invalid or unnormalisable volume, invalid OHLCV values or
/// unsupported aggregation.
pub fn updates_from_base_for_with_session(
    series: &SeriesKey,
    canonical: Option<&CanonicalSymbol>,
    base_tf: Timeframe,
    target_tf: Timeframe,
    bars: Vec<RawBar>,
    adapter: &str,
    session: SessionCalendar,
) -> Result<Vec<BarUpdate>, AdapterError> {
    let Some(canonical) = canonical else {
        return updates_from_base(series, base_tf, target_tf, bars, adapter, session);
    };
    if canonical.volume_unit() == VolumeUnit::BaseAsset {
        return updates_from_base(series, base_tf, target_tf, bars, adapter, session);
    }
    let mut normalized = Vec::with_capacity(bars.len());
    for bar in bars {
        let volume = normalize_volume(
            bar.volume,
            canonical.volume_unit(),
            canonical.contract_size(),
            adapter,
            "candle",
        )?;
        normalized.push(RawBar { volume, ..bar });
    }
    updates_from_base(series, base_tf, target_tf, normalized, adapter, session)
}
/// Converts base-interval venue candles into target-timeframe updates.
///
/// When base and target timeframes are equal, bars are only sorted, deduplicated and
/// converted to Closed/Forming updates. When the target is derived, complete base candles
/// are aggregated with ochart-data and an in-progress base candle yields a forming target
/// bar. Closed updates are returned in ascending time order before any forming update.
pub(crate) fn updates_from_base(
    series: &SeriesKey,
    base_tf: Timeframe,
    target_tf: Timeframe,
    bars: Vec<RawBar>,
    adapter: &str,
    session: SessionCalendar,
) -> Result<Vec<BarUpdate>, AdapterError> {
    let bars = normalize_raw_bars(bars);
    if base_tf == target_tf {
        let mut closed_updates = Vec::with_capacity(bars.len());
        let mut forming_updates = Vec::new();
        for bar in bars {
            match bar.status {
                BarStatus::Closed => {
                    closed_updates.push(BarUpdate::Closed(series.clone(), bar.to_closed()?));
                }
                BarStatus::Forming => forming_updates.push(bar),
            }
        }
        for bar in forming_updates {
            closed_updates.push(BarUpdate::Forming(series.clone(), bar.to_forming()?));
        }
        return Ok(closed_updates);
    }
    if !can_aggregate(base_tf, target_tf) {
        return Err(adapter_error(
            adapter,
            format!(
                "timeframe {} cannot be aggregated from {}",
                target_tf.code(),
                base_tf.code()
            ),
        ));
    }
    let mut closed_base = Vec::new();
    let mut forming_base: Option<FormingBar> = None;
    for bar in bars {
        match bar.status {
            BarStatus::Closed => closed_base.push(bar.to_closed()?),
            BarStatus::Forming => forming_base = Some(bar.to_forming()?),
        }
    }
    if let Some(forming) = forming_base
        && closed_base
            .binary_search_by_key(&forming.time(), ClosedBar::time)
            .is_ok()
    {
        forming_base = None;
    }
    let (closed_targets, forming_target) = try_aggregate_with_forming_and_session(
        base_tf,
        target_tf,
        &closed_base,
        forming_base.as_ref(),
        Some(&session),
    )
    .map_err(|error| aggregation_error(adapter, error))?;
    let mut updates =
        Vec::with_capacity(closed_targets.len() + usize::from(forming_target.is_some()));
    for bar in closed_targets {
        updates.push(BarUpdate::Closed(series.clone(), bar));
    }
    if let Some(bar) = forming_target {
        updates.push(BarUpdate::Forming(series.clone(), bar));
    }
    Ok(updates)
}

/// Batch aggregation helper shared with live state.
pub(crate) fn aggregate_batch(
    base_tf: Timeframe,
    target_tf: Timeframe,
    closed: &[ClosedBar],
    forming: Option<&FormingBar>,
    adapter: &str,
    session: SessionCalendar,
) -> Result<(Vec<ClosedBar>, Option<FormingBar>), AdapterError> {
    try_aggregate_with_forming_and_session(base_tf, target_tf, closed, forming, Some(&session))
        .map_err(|error| aggregation_error(adapter, error))
}

fn aggregation_error(adapter: &str, error: AggregationError) -> AdapterError {
    adapter_error(adapter, format!("aggregation failed: {error}"))
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = if month <= 2 { year - 1 } else { year };
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn parse_digits(bytes: &[u8], adapter: &str, context: &str) -> Result<i64, AdapterError> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(adapter_error(
            adapter,
            format!("{context}: expected decimal digits"),
        ));
    }
    let mut value: i64 = 0;
    for byte in bytes {
        value = value
            .checked_mul(10)
            .and_then(|current| current.checked_add(i64::from(byte - b'0')))
            .ok_or_else(|| adapter_error(adapter, format!("{context}: number overflows")))?;
    }
    Ok(value)
}

/// Parses an RFC 3339 timestamp with a mandatory timezone into UTC epoch milliseconds.
///
/// Accepts up to nine fractional second digits (nanoseconds are truncated to milliseconds)
/// and Z or +/-HH:MM offsets. Used for Kraken and Coinbase textual timestamps.
pub(crate) fn parse_rfc3339_ms(
    text: &str,
    adapter: &str,
    context: &str,
) -> Result<Time, AdapterError> {
    let error = |detail: &str| adapter_error(adapter, format!("{context}: {detail}"));
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || (bytes[10] != b'T' && bytes[10] != b't')
    {
        return Err(error("expected YYYY-MM-DDTHH:MM:SS with timezone"));
    }
    for (index, byte) in bytes.iter().enumerate().take(19) {
        if matches!(index, 4 | 7 | 10 | 13 | 16) {
            continue;
        }
        if !byte.is_ascii_digit() {
            return Err(error("expected YYYY-MM-DDTHH:MM:SS with timezone"));
        }
    }
    if bytes[13] != b':' || bytes[16] != b':' {
        return Err(error("expected YYYY-MM-DDTHH:MM:SS with timezone"));
    }
    let year = parse_digits(&bytes[0..4], adapter, context)?;
    let month = parse_digits(&bytes[5..7], adapter, context)?;
    let day = parse_digits(&bytes[8..10], adapter, context)?;
    let hour = parse_digits(&bytes[11..13], adapter, context)?;
    let minute = parse_digits(&bytes[14..16], adapter, context)?;
    let second = parse_digits(&bytes[17..19], adapter, context)?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(error("date is out of range"));
    }
    if hour > 23 || minute > 59 || second > 59 {
        return Err(error("time of day is out of range"));
    }
    let mut index = 19;
    let mut millis: i64 = 0;
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        let digits = &bytes[start..index];
        if digits.is_empty() || digits.len() > 9 {
            return Err(error("fractional seconds must use 1 to 9 digits"));
        }
        let mut factor = 100_i64;
        for byte in digits.iter().take(3) {
            millis += i64::from(byte - b'0') * factor;
            factor /= 10;
        }
    }
    if index >= bytes.len() {
        return Err(error("timestamp is missing a UTC offset"));
    }
    let offset_seconds = match bytes[index] {
        b'Z' | b'z' => {
            if index + 1 != bytes.len() {
                return Err(error("unexpected characters after Z"));
            }
            0
        }
        sign @ (b'+' | b'-') => {
            let rest = &bytes[index + 1..];
            if rest.len() != 5 || rest[2] != b':' {
                return Err(error("UTC offset must use +HH:MM or -HH:MM"));
            }
            let offset_hour = parse_digits(&rest[0..2], adapter, context)?;
            let offset_minute = parse_digits(&rest[3..5], adapter, context)?;
            if offset_hour > 23 || offset_minute > 59 {
                return Err(error("UTC offset is out of range"));
            }
            let magnitude = offset_hour * 3_600 + offset_minute * 60;
            if sign == b'+' { magnitude } else { -magnitude }
        }
        _ => return Err(error("timestamp is missing a UTC offset")),
    };
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)
        .and_then(|value| value.checked_add(hour * 3_600 + minute * 60 + second))
        .and_then(|value| value.checked_sub(offset_seconds))
        .ok_or_else(|| error("timestamp overflows"))?;
    seconds
        .checked_mul(1_000)
        .and_then(|value| value.checked_add(millis))
        .ok_or_else(|| error("timestamp overflows milliseconds"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::{ContractStyle, Expiry, MarketType};

    #[test]
    fn raw_bar_validates_ohlcv() {
        let bar = RawBar::new(0, 10.0, 12.0, 8.0, 11.0, 5.0, BarStatus::Closed).expect("valid");
        let closed = bar.to_closed().expect("closed");
        assert_eq!(closed.close(), 11.0);
        assert!(bar.to_forming().is_ok());
        assert!(RawBar::new(0, 10.0, 9.0, 8.0, 9.5, 1.0, BarStatus::Closed).is_err());
        assert!(RawBar::new(0, f64::NAN, 12.0, 8.0, 11.0, 1.0, BarStatus::Closed).is_err());
        assert!(RawBar::new(0, 10.0, 12.0, 8.0, 11.0, -1.0, BarStatus::Closed).is_err());
        assert!(RawBar::new(0, 10.0, f64::INFINITY, 8.0, 11.0, 1.0, BarStatus::Closed).is_err());
    }

    #[test]
    fn json_helpers_parse_numbers_strings_and_reject_garbage() {
        let value = parse_json_value(br#"{"a":"12.5","b":3,"c":true,"d":"x"}"#, "test", "ctx")
            .expect("json");
        let object = as_object(&value, "test", "ctx").expect("object");
        let a = field(object, "a", "test", "ctx").expect("a");
        assert_eq!(value_f64(a, "test", "ctx").expect("f64"), 12.5);
        let b = field(object, "b", "test", "ctx").expect("b");
        assert_eq!(value_i64(b, "test", "ctx").expect("i64"), 3);
        let c = field(object, "c", "test", "ctx").expect("c");
        assert!(value_bool(c, "test", "ctx").expect("bool"));
        let d = field(object, "d", "test", "ctx").expect("d");
        assert_eq!(value_str(d, "test", "ctx").expect("str"), "x");
        assert!(field(object, "missing", "test", "ctx").is_err());
        assert!(value_f64(&Value::String("NaN".to_owned()), "test", "ctx").is_err());
        assert!(value_f64(&Value::String("inf".to_owned()), "test", "ctx").is_err());
        assert!(value_i64(&Value::String("1.5".to_owned()), "test", "ctx").is_err());
        assert!(value_i64(&Value::Bool(true), "test", "ctx").is_err());
        assert!(parse_json_value(b"", "test", "ctx").is_err());
        assert!(parse_json_value(b"{not json", "test", "ctx").is_err());
        let oversized = vec![b' '; MAX_HISTORY_BODY_BYTES + 1];
        assert!(parse_json_value(&oversized, "test", "ctx").is_err());
        assert!(as_object(&Value::Array(Vec::new()), "test", "ctx").is_err());
        assert!(parse_json_text("", "test", "ctx").is_err());
        assert!(parse_json_text("[]", "test", "ctx").is_ok());
        assert_eq!(seconds_to_ms(2, "test", "ctx").expect("ms"), 2_000);
        assert!(seconds_to_ms(i64::MAX, "test", "ctx").is_err());
        assert!(now_ms() > 1_700_000_000_000);
    }

    #[test]
    fn rfc3339_parses_utc_offsets_fractions_and_leap_days() {
        assert_eq!(
            parse_rfc3339_ms("1970-01-01T00:00:00Z", "test", "ctx").expect("epoch"),
            0
        );
        assert_eq!(
            parse_rfc3339_ms("2026-01-01T00:00:00Z", "test", "ctx").expect("2026"),
            1_767_225_600_000
        );
        assert_eq!(
            parse_rfc3339_ms("2026-01-01T00:00:00.123456789Z", "test", "ctx").expect("nanos"),
            1_767_225_600_123
        );
        assert_eq!(
            parse_rfc3339_ms("2026-01-01T01:30:00+01:30", "test", "ctx").expect("offset"),
            1_767_225_600_000
        );
        assert_eq!(
            parse_rfc3339_ms("2025-12-31T23:00:00-01:00", "test", "ctx").expect("negative offset"),
            1_767_225_600_000
        );
        assert_eq!(
            parse_rfc3339_ms("2024-02-29T12:00:00.5Z", "test", "ctx").expect("leap day"),
            1_709_208_000_500
        );
        for bad in [
            "",
            "2026-01-01",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2025-02-29T00:00:00Z",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:00:60Z",
            "2026-01-01T00:00:00",
            "2026-01-01T00:00:00.Z",
            "2026-01-01T00:00:00.1234567890Z",
            "2026-01-01T00:00:00+1:00",
            "2026-01-01T00:00:00Zx",
            "2026/01/01T00:00:00Z",
        ] {
            assert!(parse_rfc3339_ms(bad, "test", "ctx").is_err(), "{bad}");
        }
    }

    #[test]
    fn normalize_sorts_and_resolves_duplicates() {
        let forming = RawBar::new(60, 10.0, 12.0, 9.0, 11.0, 1.0, BarStatus::Forming).expect("bar");
        let closed = RawBar::new(60, 10.0, 13.0, 9.0, 12.0, 2.0, BarStatus::Closed).expect("bar");
        let other = RawBar::new(0, 10.0, 12.0, 9.0, 11.0, 1.0, BarStatus::Closed).expect("bar");
        let normalized = normalize_raw_bars(vec![forming, closed, other]);
        assert_eq!(normalized.len(), 2);
        assert_eq!(normalized[0].time, 0);
        assert_eq!(normalized[1].time, 60);
        assert_eq!(normalized[1].status, BarStatus::Closed);
        assert_eq!(normalized[1].high, 13.0);

        let closed_first = normalize_raw_bars(vec![
            RawBar::new(0, 10.0, 12.0, 9.0, 11.0, 1.0, BarStatus::Closed).expect("bar"),
            RawBar::new(0, 10.0, 14.0, 9.0, 11.0, 1.0, BarStatus::Forming).expect("bar"),
        ]);
        assert_eq!(closed_first.len(), 1);
        assert_eq!(closed_first[0].status, BarStatus::Closed);
    }

    #[test]
    fn updates_from_base_native_and_derived() {
        let series = SeriesKey::new("DEMO", "TEST", Timeframe::M5).expect("series");
        let base: Vec<RawBar> = (0..12)
            .map(|index| {
                let open = 10.0 + index as f64;
                RawBar::new(
                    index * 60_000,
                    open,
                    open + 2.0,
                    open - 1.0,
                    open + 0.5,
                    1.0,
                    if index == 11 {
                        BarStatus::Forming
                    } else {
                        BarStatus::Closed
                    },
                )
                .expect("bar")
            })
            .collect();
        let updates = updates_from_base(
            &series,
            Timeframe::M1,
            Timeframe::M5,
            base,
            "test",
            SessionCalendar::utc(),
        )
        .expect("aggregate");
        assert_eq!(updates.len(), 3);
        assert!(!updates[0].is_forming());
        assert!(!updates[1].is_forming());
        assert!(updates[2].is_forming());
        match &updates[0] {
            BarUpdate::Closed(key, bar) => {
                assert_eq!(key, &series);
                assert_eq!(bar.time(), 0);
                assert_eq!(bar.open(), 10.0);
                assert_eq!(bar.close(), 14.5);
                assert_eq!(bar.volume(), 5.0);
            }
            other => panic!("expected closed, got {other:?}"),
        }
        match &updates[2] {
            BarUpdate::Forming(_, bar) => {
                assert_eq!(bar.time(), 10 * 60_000);
                assert_eq!(bar.open(), 20.0);
                assert_eq!(bar.close(), 21.5);
            }
            other => panic!("expected forming, got {other:?}"),
        }

        let native_series = SeriesKey::new("DEMO", "TEST", Timeframe::M1).expect("series");
        let raw = vec![RawBar::new(0, 10.0, 12.0, 9.0, 11.0, 1.0, BarStatus::Closed).expect("bar")];
        let native = updates_from_base(
            &native_series,
            Timeframe::M1,
            Timeframe::M1,
            raw.clone(),
            "test",
            SessionCalendar::utc(),
        )
        .expect("native");
        assert_eq!(native.len(), 1);
        assert!(matches!(&native[0], BarUpdate::Closed(key, _) if key == &native_series));

        assert!(
            updates_from_base(
                &series,
                Timeframe::H1,
                Timeframe::M5,
                raw,
                "test",
                SessionCalendar::utc(),
            )
            .is_err()
        );
        let batch = aggregate_batch(
            Timeframe::M1,
            Timeframe::M5,
            &[ClosedBar::new(0, 10.0, 12.0, 9.0, 11.0, 1.0).expect("bar")],
            None,
            "test",
            SessionCalendar::utc(),
        )
        .expect("batch");
        assert!(batch.0.is_empty());
    }

    #[test]
    fn volume_unit_conversion_handles_contracts_and_preserves_base_and_quote() {
        assert_eq!(
            normalize_volume(3.0, VolumeUnit::BaseAsset, None, "test", "candle").expect("base"),
            3.0
        );
        assert_eq!(
            normalize_volume(3.0, VolumeUnit::QuoteAsset, None, "test", "candle").expect("quote"),
            3.0
        );
        assert_eq!(
            normalize_volume(3.0, VolumeUnit::Contracts, Some(100.0), "test", "candle")
                .expect("contracts"),
            300.0
        );
        assert_eq!(
            normalize_volume(2.5, VolumeUnit::Contracts, Some(0.01), "test", "candle")
                .expect("nano"),
            0.025
        );
        assert!(normalize_volume(3.0, VolumeUnit::Contracts, None, "test", "candle").is_err());
        assert!(normalize_volume(3.0, VolumeUnit::Contracts, Some(0.0), "test", "candle").is_err());
        assert!(
            normalize_volume(3.0, VolumeUnit::Contracts, Some(f64::NAN), "test", "candle").is_err()
        );
        assert!(normalize_volume(-1.0, VolumeUnit::BaseAsset, None, "test", "candle").is_err());
        assert!(
            normalize_volume(f64::INFINITY, VolumeUnit::BaseAsset, None, "test", "candle").is_err()
        );

        let expiry = Expiry::parse("2026-03-27").expect("expiry");
        let symbol = CanonicalSymbol::for_instrument(
            "BINANCE",
            "BTCUSD_270326",
            "BTCUSD_270326",
            "BTC/USD 270326",
            "BTC",
            "USD",
            "BTC / USD 27Mar26",
            MarketType::Future,
            Some(expiry),
            ContractStyle::Inverse,
            VolumeUnit::Contracts,
            Some(100.0),
        )
        .expect("symbol");
        assert_eq!(volume_unit_label(VolumeUnit::Contracts), "Contracts");
        assert_eq!(volume_label(&symbol), "Contracts (100 BTC per contract)");
        let series = symbol.series_key(Timeframe::M1).expect("series");
        let raw = vec![RawBar::new(0, 10.0, 12.0, 9.0, 11.0, 2.0, BarStatus::Closed).expect("bar")];
        let updates = updates_from_base_for(
            &series,
            Some(&symbol),
            Timeframe::M1,
            Timeframe::M1,
            raw,
            "test",
        )
        .expect("normalized updates");
        assert!(
            matches!(&updates[0], BarUpdate::Closed(key, bar) if key == &series && bar.volume() == 200.0)
        );
    }
}
