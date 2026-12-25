//! Axis tick generation: nice price ticks (linear and logarithmic) and calendar-aware time
//! ticks in the display timezone.

use ochart_core::civil::{DateTime, TimeZone, Weekday};
use ochart_core::format::{decimals_for_step, format_price};

use crate::model::SeriesData;
use crate::scale::{PriceScale, TimeScale, series_bar_step_ms};

/// One price-axis tick with its pixel position.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceTick {
    /// Tick price.
    pub price: f64,
    /// Formatted label (grouped digits, tick-precision decimals).
    pub label: String,
    /// Pixel y coordinate for the tick line.
    pub y: f32,
}

/// One time-axis tick positioned at a bar slot.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeTick {
    /// Bar slot index of the boundary bar.
    pub index: usize,
    /// UTC open time of the boundary bar.
    pub time: i64,
    /// Pixel x coordinate of the bar centre.
    pub x: f32,
    /// Formatted label in the display timezone.
    pub label: String,
}

/// Rounds a raw step up to the nearest "nice" value of the form `1`, `2`, `2.5` or `5` times a
/// power of ten. Non-finite or non-positive input returns `1.0`.
pub fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let exponent = raw.log10().floor();
    let power = 10f64.powf(exponent);
    let fraction = raw / power;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 2.5 {
        2.5
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * power
}

/// Generates price ticks for a scale inside the plot `[top, top + height]`.
///
/// Linear scales use nice steps (`1`, `2`, `2.5`, `5` × 10^n) chosen so at most `max_ticks`
/// ticks appear. Logarithmic scales prefer `1/2/5` multiples inside each decade when between 2
/// and `max_ticks` fit, and otherwise fall back to nice linear steps positioned through the log
/// mapping. Labels use the decimal precision of the chosen step. Degenerate plots or scales
/// return an empty list.
pub fn price_ticks(scale: &PriceScale, top: f32, height: f32, max_ticks: usize) -> Vec<PriceTick> {
    if !top.is_finite() || !height.is_finite() || height <= 0.0 {
        return Vec::new();
    }
    let max_ticks = max_ticks.clamp(2, 16);
    let (lo, hi) = scale.sanitized();
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return Vec::new();
    }
    if scale.effective_log()
        && let Some(ticks) = log_price_ticks(scale, lo, hi, top, height, max_ticks)
    {
        return ticks;
    }
    linear_price_ticks(scale, lo, hi, top, height, max_ticks)
}

fn linear_price_ticks(
    scale: &PriceScale,
    lo: f64,
    hi: f64,
    top: f32,
    height: f32,
    max_ticks: usize,
) -> Vec<PriceTick> {
    let range = hi - lo;
    if !range.is_finite() || range <= 0.0 {
        return Vec::new();
    }
    let target = max_ticks.max(1) as f64;
    let ticks = linear_ticks_with_step(scale, lo, hi, top, height, range / target);
    if ticks.len() >= 2 {
        return ticks;
    }
    // A range that straddles zero (or otherwise falls between two multiples) can yield a single
    // tick with the coarse step; retry with twice the density so the axis still has a scale.
    let denser = linear_ticks_with_step(scale, lo, hi, top, height, range / (target * 2.0));
    if denser.len() > ticks.len() {
        denser
    } else {
        ticks
    }
}

fn linear_ticks_with_step(
    scale: &PriceScale,
    lo: f64,
    hi: f64,
    top: f32,
    height: f32,
    raw_step: f64,
) -> Vec<PriceTick> {
    let step = nice_step(raw_step);
    if !step.is_finite() || step <= 0.0 {
        return Vec::new();
    }
    let decimals = decimals_for_step(step);
    let start = (lo / step).ceil() * step;
    let tolerance = step * 1e-9;
    let mut ticks = Vec::new();
    for index in 0..=512 {
        let price = start + index as f64 * step;
        if price > hi + tolerance {
            break;
        }
        if price < lo - tolerance {
            continue;
        }
        let normalized = if price.abs() <= tolerance { 0.0 } else { price };
        ticks.push(PriceTick {
            price: normalized,
            label: format_price(normalized, decimals),
            y: scale.price_to_y(normalized, top, height),
        });
    }
    ticks
}

fn log_price_ticks(
    scale: &PriceScale,
    lo: f64,
    hi: f64,
    top: f32,
    height: f32,
    max_ticks: usize,
) -> Option<Vec<PriceTick>> {
    if lo <= 0.0 || hi <= 0.0 {
        return None;
    }
    let min_exponent = lo.log10().floor() as i32 - 1;
    let max_exponent = hi.log10().ceil() as i32 + 1;
    let mut candidates: Vec<(f64, u32)> = Vec::new();
    let tolerance = 1e-9;
    for exponent in min_exponent..=max_exponent {
        let power = 10f64.powi(exponent);
        let decimals = if exponent >= 0 { 0 } else { (-exponent) as u32 };
        for multiple in [1.0, 2.0, 5.0] {
            let value = multiple * power;
            if value >= lo * (1.0 - tolerance) && value <= hi * (1.0 + tolerance) {
                let duplicate = candidates
                    .last()
                    .is_some_and(|(previous, _)| (value - previous).abs() <= previous.abs() * 1e-9);
                if !duplicate {
                    candidates.push((value, decimals));
                }
            }
        }
    }
    candidates.sort_by(|left, right| left.0.total_cmp(&right.0));
    if candidates.len() < 2 || candidates.len() > max_ticks {
        return None;
    }
    Some(
        candidates
            .into_iter()
            .map(|(value, decimals)| PriceTick {
                price: value,
                label: format_price(value, decimals),
                y: scale.price_to_y(value, top, height),
            })
            .collect(),
    )
}

/// Calendar boundary granularity used by [`time_ticks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeGranularity {
    /// Every `n` seconds (`1`, `5`, `15` or `30`).
    Second(u32),
    /// Every `n` minutes (`1`, `5`, `15` or `30`).
    Minute(u32),
    /// Every `n` hours (`1`, `2`, `4`, `6` or `12`).
    Hour(u32),
    /// Local midnight.
    Day,
    /// Local Monday midnight.
    Week,
    /// First day of every `n`-th month (`1` or `3`).
    Month(u32),
    /// First day of every `n`-th year.
    Year(u32),
}

impl TimeGranularity {
    /// Rough duration of one step in milliseconds, used to pick a readable granularity.
    pub const fn duration_hint_ms(self) -> i64 {
        const SECOND: i64 = 1_000;
        const MINUTE: i64 = 60 * SECOND;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        const MONTH: i64 = 2_629_746_000;
        const YEAR: i64 = 31_556_952_000;
        match self {
            Self::Second(n) => n as i64 * SECOND,
            Self::Minute(n) => n as i64 * MINUTE,
            Self::Hour(n) => n as i64 * HOUR,
            Self::Day => DAY,
            Self::Week => 7 * DAY,
            Self::Month(n) => n as i64 * MONTH,
            Self::Year(n) => n as i64 * YEAR,
        }
    }

    /// True when the granularity is finer than one day.
    pub const fn is_sub_day(self) -> bool {
        matches!(self, Self::Second(_) | Self::Minute(_) | Self::Hour(_))
    }

    /// True when the local wall-clock time of `parts` sits on a boundary of this granularity.
    pub fn is_boundary(self, parts: &DateTime) -> bool {
        let at_midnight =
            parts.hour == 0 && parts.minute == 0 && parts.second == 0 && parts.millisecond == 0;
        match self {
            Self::Second(n) => {
                let n = n.max(1);
                let ms_of_day = u64::from(parts.hour) * 3_600_000
                    + u64::from(parts.minute) * 60_000
                    + u64::from(parts.second) * 1_000
                    + u64::from(parts.millisecond);
                ms_of_day % (u64::from(n) * 1_000) == 0
            }
            Self::Minute(n) => {
                let n = n.max(1);
                parts.second == 0 && parts.millisecond == 0 && parts.minute.is_multiple_of(n)
            }
            Self::Hour(n) => {
                let n = n.max(1);
                parts.minute == 0
                    && parts.second == 0
                    && parts.millisecond == 0
                    && parts.hour.is_multiple_of(n)
            }
            Self::Day => at_midnight,
            Self::Week => at_midnight && parts.weekday == Weekday::Monday,
            Self::Month(n) => {
                let n = n.max(1);
                at_midnight && parts.day == 1 && (parts.month - 1).is_multiple_of(n)
            }
            Self::Year(n) => {
                let n = i64::from(n.max(1));
                at_midnight && parts.month == 1 && parts.day == 1 && parts.year.rem_euclid(n) == 0
            }
        }
    }

    /// Formats the label for a boundary at `parts` given the visible time span.
    pub fn label(self, parts: &DateTime, span_ms: i64) -> String {
        match self {
            Self::Second(_) => parts.format("%H:%M:%S"),
            Self::Minute(_) | Self::Hour(_) => parts.format("%H:%M"),
            Self::Day | Self::Week => parts.format("%b %d"),
            Self::Month(_) => {
                if span_ms >= 300 * 86_400_000 {
                    parts.format("%b %Y")
                } else {
                    parts.format("%b")
                }
            }
            Self::Year(_) => parts.format("%Y"),
        }
    }
}

const MIN_TIME_TICK_SPACING_PX: f32 = 48.0;

const GRANULARITIES: [TimeGranularity; 21] = [
    TimeGranularity::Second(1),
    TimeGranularity::Second(5),
    TimeGranularity::Second(15),
    TimeGranularity::Second(30),
    TimeGranularity::Minute(1),
    TimeGranularity::Minute(5),
    TimeGranularity::Minute(15),
    TimeGranularity::Minute(30),
    TimeGranularity::Hour(1),
    TimeGranularity::Hour(2),
    TimeGranularity::Hour(4),
    TimeGranularity::Hour(6),
    TimeGranularity::Hour(12),
    TimeGranularity::Day,
    TimeGranularity::Week,
    TimeGranularity::Month(1),
    TimeGranularity::Month(3),
    TimeGranularity::Year(1),
    TimeGranularity::Year(2),
    TimeGranularity::Year(5),
    TimeGranularity::Year(10),
];

/// Picks the calendar granularity that keeps labels at least `48 px` apart.
fn choose_granularity(bar_step_ms: i64, bar_width: f32) -> TimeGranularity {
    let width = bar_width.max(TimeScale::MIN_BAR_WIDTH);
    let step = bar_step_ms.max(1) as f32;
    let gap_ms = ((MIN_TIME_TICK_SPACING_PX / width) * step).max(step);
    let gap = if gap_ms.is_finite() && gap_ms >= 0.0 {
        gap_ms as i64
    } else {
        i64::MAX
    };
    GRANULARITIES
        .into_iter()
        .find(|granularity| granularity.duration_hint_ms() >= gap)
        .unwrap_or(TimeGranularity::Year(10))
}

/// Generates time-axis ticks for the visible range of `series`.
///
/// Ticks are placed on the bars whose local wall-clock time (in `tz`) falls on a calendar
/// boundary: seconds/minutes/hours for intraday zoom, local days/weeks/months/years for wider
/// views. The granularity is chosen from the bar spacing so labels are at least about 48 px
/// apart. Display timezones are view-only: bar times stay UTC epoch milliseconds.
#[allow(clippy::too_many_arguments)]
pub fn time_ticks(
    time: &TimeScale,
    series: &SeriesData,
    plot_left: f32,
    plot_width: f32,
    tz: &TimeZone,
    max_ticks: usize,
) -> Vec<TimeTick> {
    if !plot_left.is_finite() || !plot_width.is_finite() || plot_width <= 0.0 {
        return Vec::new();
    }
    let total = series.total_slots();
    let Some((first, last)) = time.data_range(plot_width, total) else {
        return Vec::new();
    };
    let (Some(first_sample), Some(last_sample)) = (series.sample_at(first), series.sample_at(last))
    else {
        return Vec::new();
    };
    let span_ms = (last_sample.time - first_sample.time).max(0);
    let step_ms = series_bar_step_ms(series).max(1);
    let granularity = choose_granularity(step_ms, time.safe_bar_width());
    let max_ticks = max_ticks.clamp(2, 64);
    let plot_right = plot_left + plot_width;
    let mut ticks = Vec::new();
    let mut last_x = f32::NEG_INFINITY;
    for index in first..=last {
        let Some(bar) = series.sample_at(index) else {
            continue;
        };
        let parts = tz.local_parts(bar.time);
        if !granularity.is_boundary(&parts) {
            continue;
        }
        let x = time.index_to_x(index as f32, plot_left, plot_width, total);
        if !x.is_finite() || x < plot_left - 0.5 || x > plot_right + 0.5 {
            continue;
        }
        if x - last_x < MIN_TIME_TICK_SPACING_PX * 0.75 {
            continue;
        }
        ticks.push(TimeTick {
            index,
            time: bar.time,
            x,
            label: granularity.label(&parts, span_ms),
        });
        last_x = x;
        if ticks.len() >= max_ticks {
            break;
        }
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SeriesKind;
    use ochart_core::ClosedBar;
    use ochart_core::civil::days_from_civil;

    fn bar(time: i64) -> ClosedBar {
        ClosedBar::new(time, 100.0, 101.0, 99.0, 100.5, 1.0).expect("bar")
    }

    #[test]
    fn nice_step_uses_one_two_two_and_a_half_and_five() {
        assert_eq!(nice_step(0.0), 1.0);
        assert_eq!(nice_step(-5.0), 1.0);
        assert_eq!(nice_step(f64::NAN), 1.0);
        assert!((nice_step(1.0) - 1.0).abs() < 1e-12);
        assert!((nice_step(1.1) - 2.0).abs() < 1e-12);
        assert!((nice_step(2.1) - 2.5).abs() < 1e-12);
        assert!((nice_step(2.6) - 5.0).abs() < 1e-12);
        assert!((nice_step(5.1) - 10.0).abs() < 1e-12);
        assert!((nice_step(0.023) - 0.025).abs() < 1e-12);
        assert!((nice_step(1234.0) - 2000.0).abs() < 1e-9);
        assert!((nice_step(0.000_31) - 0.0005).abs() < 1e-12);
    }

    #[test]
    fn linear_price_ticks_are_nice_and_positioned() {
        let scale = PriceScale {
            auto: false,
            min: 100.0,
            max: 200.0,
            log: false,
            padding: 0.08,
        };
        let ticks = price_ticks(&scale, 0.0, 200.0, 6);
        let prices: Vec<f64> = ticks.iter().map(|tick| tick.price).collect();
        assert_eq!(prices, vec![100.0, 120.0, 140.0, 160.0, 180.0, 200.0]);
        assert_eq!(ticks[0].label, "100");
        assert_eq!(ticks[5].label, "200");
        assert!((ticks[0].y - 200.0).abs() < 1e-4);
        assert!((ticks[5].y - 0.0).abs() < 1e-4);
        assert!((ticks[3].y - 80.0).abs() < 1e-3);

        // Fractional prices pick enough decimals.
        let mut small = PriceScale::new();
        small.set_manual(1.0, 1.01);
        let ticks = price_ticks(&small, 0.0, 100.0, 5);
        assert!(ticks.len() >= 3);
        assert!(ticks.iter().all(|tick| tick.label.contains('.')));
        assert_eq!(ticks.first().map(|tick| tick.price), Some(1.0));
        assert!(
            ticks
                .iter()
                .all(|tick| tick.price >= 1.0 && tick.price <= 1.01 + 1e-9)
        );
        // 2.5 steps appear when the raw step lands between 2 and 2.5.
        let mut mid = PriceScale::new();
        mid.set_manual(0.0, 12.0);
        let ticks = price_ticks(&mid, 0.0, 120.0, 5);
        let prices: Vec<f64> = ticks.iter().map(|tick| tick.price).collect();
        assert_eq!(prices, vec![0.0, 2.5, 5.0, 7.5, 10.0]);
        assert_eq!(ticks[1].label, "2.5");
    }

    #[test]
    fn price_ticks_handle_log_scales_and_fallbacks() {
        let mut scale = PriceScale::new();
        scale.set_manual(1.0, 1000.0);
        scale.set_log(true);
        let ticks = price_ticks(&scale, 0.0, 300.0, 12);
        let prices: Vec<f64> = ticks.iter().map(|tick| tick.price).collect();
        assert_eq!(
            prices,
            vec![1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0]
        );
        assert_eq!(ticks[0].label, "1");
        assert_eq!(ticks[9].label, "1,000");
        assert!((ticks[0].y - 300.0).abs() < 1e-3);
        assert!((ticks[9].y - 0.0).abs() < 1e-3);
        assert!(
            (ticks[3].y - 200.0).abs() < 1e-3,
            "10 is one third of 3 decades down"
        );
        // With too few allowed ticks the scale falls back to nice linear steps through log y.
        let sparse = price_ticks(&scale, 0.0, 300.0, 6);
        assert!(sparse.len() <= 7 && sparse.len() >= 4);
        assert!(sparse.iter().any(|tick| (tick.price - 1000.0).abs() < 1e-9));
        for pair in sparse.windows(2) {
            assert!(pair[0].y > pair[1].y, "ticks ordered top-down by price");
        }
        // Sub-unit log ticks format with decimals.
        let mut small = PriceScale::new();
        small.set_manual(0.001, 1.0);
        small.set_log(true);
        let ticks = price_ticks(&small, 0.0, 100.0, 16);
        assert!(ticks.iter().any(|tick| tick.label == "0.001"));
        assert!(ticks.iter().any(|tick| tick.label == "0.01"));
        assert!(ticks.iter().any(|tick| tick.label == "0.1"));
    }

    #[test]
    fn price_ticks_are_safe_on_degenerate_inputs() {
        let scale = PriceScale::new();
        assert!(price_ticks(&scale, 0.0, 0.0, 5).is_empty());
        assert!(price_ticks(&scale, f32::NAN, 100.0, 5).is_empty());
        let ticks = price_ticks(&scale, 0.0, 100.0, 1);
        assert!(ticks.len() >= 2);
        assert!(
            ticks
                .iter()
                .all(|tick| tick.y.is_finite() && tick.price.is_finite())
        );
        let broken = PriceScale {
            auto: false,
            min: f64::NAN,
            max: f64::NAN,
            log: true,
            padding: 0.08,
        };
        let ticks = price_ticks(&broken, 0.0, 100.0, 5);
        assert!(ticks.iter().all(|tick| tick.y.is_finite()));
    }

    #[test]
    fn time_granularities_detect_local_boundaries() {
        let tz = TimeZone::bundled("America/New_York").expect("NY");
        let instant = (days_from_civil(2026, 3, 8) * 86_400 + 7 * 3600) * 1000; // 03:00 EDT
        let parts = tz.local_parts(instant);
        assert_eq!(parts.hour, 3);
        assert!(TimeGranularity::Hour(1).is_boundary(&parts));
        assert!(TimeGranularity::Hour(3).is_boundary(&parts));
        assert!(!TimeGranularity::Hour(2).is_boundary(&parts));
        assert!(TimeGranularity::Minute(15).is_boundary(&parts));
        assert!(!TimeGranularity::Day.is_boundary(&parts));
        assert_eq!(TimeGranularity::Minute(15).label(&parts, 0), "03:00");
        assert_eq!(TimeGranularity::Second(1).label(&parts, 0), "03:00:00");
        let midnight = tz.local_parts((days_from_civil(2026, 3, 9) * 86_400 + 4 * 3600) * 1000);
        assert_eq!((midnight.day, midnight.hour), (9, 0));
        assert!(TimeGranularity::Day.is_boundary(&midnight));
        assert!(
            TimeGranularity::Week.is_boundary(&midnight),
            "2026-03-09 is a Monday"
        );
        assert_eq!(TimeGranularity::Day.label(&midnight, 0), "Mar 09");
        let month = tz.local_parts((days_from_civil(2026, 4, 1) * 86_400 + 4 * 3600) * 1000);
        assert_eq!((month.month, month.day), (4, 1));
        assert!(TimeGranularity::Month(1).is_boundary(&month));
        assert!(TimeGranularity::Month(3).is_boundary(&month));
        assert_eq!(TimeGranularity::Month(1).label(&month, 0), "Apr");
        assert_eq!(
            TimeGranularity::Month(1).label(&month, 400 * 86_400_000),
            "Apr 2026"
        );
        let new_year = tz.local_parts((days_from_civil(2028, 1, 1) * 86_400 + 5 * 3600) * 1000);
        assert!(TimeGranularity::Year(1).is_boundary(&new_year));
        assert!(TimeGranularity::Year(2).is_boundary(&new_year));
        assert!(!TimeGranularity::Year(5).is_boundary(&new_year));
        assert_eq!(TimeGranularity::Year(1).label(&new_year, 0), "2028");
        assert!(TimeGranularity::Second(5).duration_hint_ms() == 5_000);
        assert!(TimeGranularity::Hour(4).is_sub_day());
        assert!(!TimeGranularity::Week.is_sub_day());
    }

    #[test]
    fn time_ticks_land_on_local_midnights_across_a_dst_change() {
        // Hourly bars from 2026-03-06 00:00 UTC through 2026-03-10 23:00 UTC (5 days, no extra).
        let start_hour = days_from_civil(2026, 3, 6) * 24;
        let bars: Vec<ClosedBar> = (0..120)
            .map(|index| bar((start_hour + index) * 3_600_000))
            .collect();
        let series = SeriesData::new("NY", SeriesKind::Line, bars);
        let tz = TimeZone::bundled("America/New_York").expect("NY");
        let mut scale = TimeScale::with_bar_width(2.0);
        scale.right_offset = 0.0;
        // 48 / 2 = 24 bars -> gap 24h -> Day granularity.
        let ticks = time_ticks(&scale, &series, 0.0, 240.0, tz, 16);
        // Five local midnights: Mar 6 05:00Z, Mar 7 05:00Z, Mar 8 05:00Z, Mar 9 04:00Z, Mar 10 04:00Z.
        let labels: Vec<&str> = ticks.iter().map(|tick| tick.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Mar 06", "Mar 07", "Mar 08", "Mar 09", "Mar 10"]
        );
        let expected_indices: Vec<usize> = vec![5, 29, 53, 76, 100];
        let actual_indices: Vec<usize> = ticks.iter().map(|tick| tick.index).collect();
        assert_eq!(actual_indices, expected_indices);
        for tick in &ticks {
            let expected_x = scale.index_to_x(tick.index as f32, 0.0, 240.0, 120);
            assert!((tick.x - expected_x).abs() < 1e-3);
            let expected_time = (start_hour + tick.index as i64) * 3_600_000;
            assert_eq!(tick.time, expected_time);
        }
    }

    #[test]
    fn time_ticks_pick_weekly_boundaries_for_daily_bars() {
        // 60 daily bars starting Thursday 2026-01-01.
        let start_day = days_from_civil(2026, 1, 1);
        let bars: Vec<ClosedBar> = (0..60)
            .map(|index| bar((start_day + index) * 86_400_000))
            .collect();
        let series = SeriesData::new("D", SeriesKind::Line, bars);
        let tz = TimeZone::utc();
        let mut scale = TimeScale::with_bar_width(8.0);
        scale.right_offset = 0.0;
        // gap = 48 / 8 * 1d = 6d -> Week.
        let ticks = time_ticks(&scale, &series, 0.0, 480.0, tz, 16);
        assert!(!ticks.is_empty());
        // 2026-01-05 is the first Monday.
        assert_eq!(ticks[0].index, 4);
        assert_eq!(ticks[0].label, "Jan 05");
        assert!(ticks.iter().all(|tick| (tick.index - 4) % 7 == 0));
        assert!(ticks.windows(2).all(|pair| pair[1].x - pair[0].x >= 48.0));
    }

    #[test]
    fn time_ticks_respect_interval_and_empty_inputs() {
        // 1-minute bars: 03:00..05:00 UTC -> 15 minute ticks with 8 px bars.
        let start_minute = days_from_civil(2026, 1, 15) * 1440 + 3 * 60;
        let bars: Vec<ClosedBar> = (0..120)
            .map(|index| bar((start_minute + index) * 60_000))
            .collect();
        let series = SeriesData::new("M", SeriesKind::Line, bars);
        let tz = TimeZone::bundled("Asia/Kolkata").expect("IST");
        let mut scale = TimeScale::with_bar_width(8.0);
        scale.right_offset = 0.0;
        // gap = 6 minutes -> Minute(15): 03:00, 03:15, 03:30, ... in Kolkata local (+05:30).
        let ticks = time_ticks(&scale, &series, 0.0, 960.0, tz, 16);
        let labels: Vec<&str> = ticks.iter().map(|tick| tick.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "08:30", "08:45", "09:00", "09:15", "09:30", "09:45", "10:00", "10:15"
            ]
        );
        assert_eq!(ticks[0].index, 0);
        // Empty series and degenerate plot dimensions produce no ticks.
        let empty = SeriesData::new("E", SeriesKind::Line, Vec::new());
        assert!(time_ticks(&scale, &empty, 0.0, 500.0, tz, 12).is_empty());
        assert!(time_ticks(&scale, &series, 0.0, 0.0, tz, 12).is_empty());
        assert!(time_ticks(&scale, &series, f32::NAN, 500.0, tz, 12).is_empty());
        assert_eq!(
            granularity_name(choose_granularity(60_000, 8.0)),
            "Minute(15)"
        );
        assert_eq!(granularity_name(choose_granularity(3_600_000, 2.0)), "Day");
        assert_eq!(granularity_name(choose_granularity(0, 100.0)), "Second(1)");
    }

    fn granularity_name(granularity: TimeGranularity) -> String {
        format!("{granularity:?}")
    }
}
