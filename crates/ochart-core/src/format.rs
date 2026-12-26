//! Deterministic numeric and time formatting helpers shared by the engine, UI and exports.
//!
//! All formatting is pure and locale independent: thousands separators are ASCII commas, decimal
//! separators are ASCII periods and non-finite values render as an em dash (`\u{2014}`). Charts
//! use these helpers so price-axis labels, last-price tags, volume readouts and exports agree on
//! precision and never panic on degenerate input.

use crate::civil::TimeZone;

/// Renders a non-finite value as an em dash.
const NON_FINITE: &str = "\u{2014}";

/// Formats a price with a fixed number of decimals and comma thousands grouping.
///
/// Values are rounded half-to-even to `decimals` fractional digits (clamped to at most 12); a
/// value that rounds to zero never carries a minus sign. Non-finite values return the em dash
/// `\u{2014}`.
///
/// ```
/// use ochart_core::format::format_price;
/// assert_eq!(format_price(12345.678, 2), "12,345.68");
/// assert_eq!(format_price(-0.001, 2), "0.00");
/// assert_eq!(format_price(f64::NAN, 2), "\u{2014}");
/// ```
pub fn format_price(value: f64, decimals: u32) -> String {
    if !value.is_finite() {
        return NON_FINITE.to_owned();
    }
    let decimals = decimals.min(12) as usize;
    let magnitude = value.abs();
    let rounded = format!("{magnitude:.decimals$}");
    let (integer, fraction) = match rounded.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (rounded.as_str(), None),
    };
    let is_zero = integer.bytes().all(|byte| byte == b'0')
        && fraction.is_none_or(|digits| digits.bytes().all(|byte| byte == b'0'));
    let negative = value.is_sign_negative() && !is_zero;

    let mut out = String::with_capacity(integer.len() + decimals + integer.len() / 3 + 2);
    if negative {
        out.push('-');
    }
    for (index, digit) in integer.bytes().enumerate() {
        if index > 0 && (integer.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(char::from(digit));
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// Chooses a sensible number of price decimals for a visible price range and price magnitude.
///
/// The range rule targets two integer digits plus enough fractional digits to keep roughly four
/// significant digits of the range:
///
/// | `high - low`      | decimals |
/// |-----------------|----------|
/// | `>= 100`        | 2        |
/// | `>= 10`         | 3        |
/// | `>= 1`          | 4        |
/// | `>= 0.1`        | 5        |
/// | `>= 0.01`       | 6        |
/// | `>= 0.001`      | 7        |
/// | smaller / zero  | 8        |
///
/// Micro-priced instruments (for example PEPE-like values around `0.00000391`) additionally get
/// a magnitude floor: the higher absolute bound is shown with at least three significant digits,
/// which adds decimals one per decade below `1e-6` (up to 12 decimals, the `format_price`
/// limit). Normal-priced ranges therefore keep the table above unchanged, while tiny values never
/// round to an all-zero label.
///
/// Non-finite bounds fall back to 2 decimals. The range is taken as `high - low`, so reversed
/// bounds are ordered automatically; a zero range also falls back to 2 decimals.
pub fn decimals_for_range(low: f64, high: f64) -> u32 {
    if !low.is_finite() || !high.is_finite() {
        return 2;
    }
    let range = (high - low).abs();
    if range <= 0.0 {
        return 2;
    }
    let range_decimals = if range >= 100.0 {
        2
    } else if range >= 10.0 {
        3
    } else if range >= 1.0 {
        4
    } else if range >= 0.1 {
        5
    } else if range >= 0.01 {
        6
    } else if range >= 0.001 {
        7
    } else {
        8
    };
    range_decimals.max(magnitude_decimals(low.abs().max(high.abs())))
}

/// Smallest number of decimals (0..=12) that prints `magnitude` with at least three significant
/// digits. Uses repeated powers of ten instead of `log10` so decade boundaries are exact.
fn magnitude_decimals(magnitude: f64) -> u32 {
    if !magnitude.is_finite() || magnitude <= 0.0 {
        return 0;
    }
    let mut scaled = magnitude;
    for decimals in 0..=12u32 {
        if scaled >= 100.0 {
            return decimals;
        }
        scaled *= 10.0;
    }
    12
}

/// Returns the number of decimal places needed to print a tick step exactly.
///
/// For example `0.25` needs 2 decimals, `2.5` needs 1, `100` needs 0 and tiny steps scale
/// normally: `5e-8` needs 8 decimals and `2.5e-8` needs 9. The result is capped at 12
/// decimals (the `format_price` limit). Non-finite or non-positive steps return 0.
pub fn decimals_for_step(step: f64) -> u32 {
    if !step.is_finite() || step <= 0.0 {
        return 0;
    }
    let mut scaled = step.abs();
    for decimals in 0..=12 {
        let rounded = scaled.round();
        // Tolerance is relative to the scaled step magnitude only: using a floor of 1.0 made
        // every step below 1e-7 look like an exact integer at 0 decimals.
        let tolerance = 1e-9 * rounded.abs().max(scaled);
        if (scaled - rounded).abs() <= tolerance {
            return decimals;
        }
        scaled *= 10.0;
    }
    12
}

/// Formats a volume with two decimals and a compact SI-style suffix.
///
/// Values with magnitude at least `1e12`, `1e9`, `1e6` or `1e3` use `T`, `B`, `M` or `K`
/// respectively; smaller values print with two decimals and no suffix. Non-finite values return
/// the em dash.
///
/// ```
/// use ochart_core::format::format_volume;
/// assert_eq!(format_volume(1_234.0), "1.23K");
/// assert_eq!(format_volume(15.5), "15.50");
/// assert_eq!(format_volume(-2_500_000.0), "-2.50M");
/// ```
pub fn format_volume(value: f64) -> String {
    if !value.is_finite() {
        return NON_FINITE.to_owned();
    }
    let magnitude = value.abs();
    let (scaled, suffix) = if magnitude >= 1e12 {
        (value / 1e12, "T")
    } else if magnitude >= 1e9 {
        (value / 1e9, "B")
    } else if magnitude >= 1e6 {
        (value / 1e6, "M")
    } else if magnitude >= 1e3 {
        (value / 1e3, "K")
    } else {
        (value, "")
    };
    format!("{scaled:.2}{suffix}")
}

/// Formats a UTC instant as local wall-clock time `HH:MM` in `tz`.
pub fn format_time_short(utc_ms: i64, tz: &TimeZone) -> String {
    tz.local_parts(utc_ms).format("%H:%M")
}

/// Formats a UTC instant as local date and time `YYYY-MM-DD HH:MM` in `tz`.
pub fn format_time_long(utc_ms: i64, tz: &TimeZone) -> String {
    tz.local_parts(utc_ms).format("%Y-%m-%d %H:%M")
}

/// Formats a UTC instant as the local calendar date `YYYY-MM-DD` in `tz`.
pub fn format_date(utc_ms: i64, tz: &TimeZone) -> String {
    tz.local_parts(utc_ms).format("%Y-%m-%d")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_price_groups_digits_and_rounds() {
        assert_eq!(format_price(0.0, 2), "0.00");
        assert_eq!(format_price(5.0, 0), "5");
        assert_eq!(format_price(999.999, 2), "1,000.00");
        assert_eq!(format_price(1_234_567.891, 2), "1,234,567.89");
        assert_eq!(format_price(-1234.5, 2), "-1,234.50");
        assert_eq!(format_price(-0.004, 2), "0.00");
        assert_eq!(format_price(-0.0, 2), "0.00");
        assert_eq!(format_price(0.000_123_456, 8), "0.00012346");
        assert_eq!(format_price(100.0, 40), "100.000000000000");
    }

    #[test]
    fn format_price_handles_non_finite_without_panicking() {
        assert_eq!(format_price(f64::NAN, 2), "\u{2014}");
        assert_eq!(format_price(f64::INFINITY, 2), "\u{2014}");
        assert_eq!(format_price(f64::NEG_INFINITY, 2), "\u{2014}");
    }

    #[test]
    fn decimals_for_range_follows_documented_table() {
        assert_eq!(decimals_for_range(90_000.0, 95_000.0), 2);
        assert_eq!(decimals_for_range(100.0, 200.0), 2);
        assert_eq!(decimals_for_range(10.0, 20.0), 3);
        assert_eq!(decimals_for_range(1.0, 2.0), 4);
        assert_eq!(decimals_for_range(0.0, 0.1), 5);
        assert_eq!(decimals_for_range(0.0, 0.01), 6);
        assert_eq!(decimals_for_range(0.0, 0.001), 7);
        assert_eq!(decimals_for_range(0.0, 0.0001), 8);
        assert_eq!(decimals_for_range(5.0, 5.0), 2);
        assert_eq!(decimals_for_range(f64::NAN, 1.0), 2);
        assert_eq!(decimals_for_range(10.0, 5.0), 4);
    }

    #[test]
    fn decimals_for_range_handles_micro_prices_and_keeps_normal_table() {
        // PEPE/SHIB/BONK-like values keep 8 decimals (3 significant digits, 10-character labels).
        assert_eq!(decimals_for_range(0.00000388, 0.00000394), 8);
        assert_eq!(decimals_for_range(0.00001198, 0.00001235), 8);
        assert_eq!(decimals_for_range(0.00002310, 0.00002395), 8);
        // Notes for the magnitude floor: an all-zero label is never produced for tiny values.
        assert_eq!(decimals_for_range(0.00000089, 0.00000094), 9);
        assert_eq!(decimals_for_range(0.00000000123, 0.00000000129), 11);
        assert_eq!(decimals_for_range(0.0, 0.000000000123), 12);
        assert_eq!(decimals_for_range(0.0, 0.0), 2);
        // Normal-priced ranges and huge numbers keep the documented table (commas stay).
        assert_eq!(decimals_for_range(45_000.0, 49_500.0), 2);
        assert_eq!(decimals_for_range(1_234_567.0, 1_234_568.5), 4);
        assert_eq!(decimals_for_range(1_234_567.0, 1_236_567.0), 2);
        assert_eq!(format_price(1_234_567.891, 2), "1,234,567.89");
    }

    #[test]
    fn decimals_for_step_recognises_decimal_steps() {
        assert_eq!(decimals_for_step(1.0), 0);
        assert_eq!(decimals_for_step(100.0), 0);
        assert_eq!(decimals_for_step(2.5), 1);
        assert_eq!(decimals_for_step(0.25), 2);
        assert_eq!(decimals_for_step(0.001), 3);
        assert_eq!(decimals_for_step(0.0), 0);
        assert_eq!(decimals_for_step(f64::NAN), 0);
        assert_eq!(decimals_for_step(123.456), 3);
    }

    #[test]
    fn decimals_for_step_handles_tiny_steps() {
        assert_eq!(decimals_for_step(1e-7), 7);
        assert_eq!(decimals_for_step(5e-8), 8);
        assert_eq!(decimals_for_step(2.5e-8), 9);
        assert_eq!(decimals_for_step(1e-9), 9);
        assert_eq!(decimals_for_step(5e-10), 10);
        assert_eq!(decimals_for_step(1.25e-11), 12);
        assert_eq!(decimals_for_step(1e-12), 12);
        assert_eq!(decimals_for_step(1e-13), 12);
        assert_eq!(decimals_for_step(f64::NAN), 0);
        assert_eq!(decimals_for_step(f64::NEG_INFINITY), 0);
        assert_eq!(decimals_for_step(-0.25), 0);
        // A tiny step is never mistaken for an exact integer at zero decimals.
        assert_ne!(decimals_for_step(5e-8), 0);
        assert_eq!(
            format_price(0.0000037, decimals_for_step(1e-7)),
            "0.0000037"
        );
        assert_eq!(
            format_price(0.000003925, decimals_for_step(2.5e-8)),
            "0.000003925"
        );
    }

    #[test]
    fn format_price_formats_micro_and_large_values() {
        assert_eq!(format_price(0.00000391, 8), "0.00000391");
        assert_eq!(format_price(0.0000037, 8), "0.00000370");
        assert_eq!(format_price(0.00001234, 8), "0.00001234");
        assert_eq!(format_price(0.00002345, 8), "0.00002345");
        assert_eq!(format_price(0.000003916, 8), "0.00000392");
        assert_eq!(format_price(0.000000123, 9), "0.000000123");
        assert_eq!(format_price(123_456_789.123, 2), "123,456,789.12");
        assert_eq!(format_price(-0.00000391, 8), "-0.00000391");
        assert_eq!(format_price(-1e-13, 8), "0.00000000");
    }

    #[test]
    fn format_volume_uses_compact_suffixes() {
        assert_eq!(format_volume(0.0), "0.00");
        assert_eq!(format_volume(12.345), "12.35");
        assert_eq!(format_volume(999.99), "999.99");
        assert_eq!(format_volume(1_000.0), "1.00K");
        assert_eq!(format_volume(1_234_567.0), "1.23M");
        assert_eq!(format_volume(2_500_000_000.0), "2.50B");
        assert_eq!(format_volume(-3_000_000_000_000.0), "-3.00T");
        assert_eq!(format_volume(f64::NAN), "\u{2014}");
    }

    #[test]
    fn time_helpers_use_the_requested_timezone() {
        // 2026-01-15T14:05:00Z
        let utc_ms =
            crate::civil::days_from_civil(2026, 1, 15) * 86_400_000 + (14 * 60 + 5) * 60_000;
        let utc = TimeZone::bundled("UTC").expect("UTC bundled");
        let new_york = TimeZone::bundled("America/New_York").expect("NY bundled");
        let kolkata = TimeZone::bundled("Asia/Kolkata").expect("Kolkata bundled");
        assert_eq!(format_time_short(utc_ms, utc), "14:05");
        assert_eq!(format_time_long(utc_ms, utc), "2026-01-15 14:05");
        assert_eq!(format_date(utc_ms, utc), "2026-01-15");
        assert_eq!(format_time_short(utc_ms, new_york), "09:05");
        assert_eq!(format_time_long(utc_ms, new_york), "2026-01-15 09:05");
        assert_eq!(format_time_short(utc_ms, kolkata), "19:35");
        // Negative timestamp: 1969-12-31T23:59:00Z
        let before_epoch = -60_000;
        assert_eq!(format_time_long(before_epoch, utc), "1969-12-31 23:59");
        assert_eq!(format_time_long(before_epoch, new_york), "1969-12-31 18:59");
    }
}
