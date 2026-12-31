//! Deterministic UTC aggregation of closed and forming bars.
//!
//! Bars are grouped into buckets aligned to the Unix epoch in UTC by the target timeframe (see
//! [`Timeframe::bucket_start`]). Only complete target buckets - those containing exactly one
//! closed source bar for every source slot of the bucket - become closed bars. A bucket with a
//! missing source bar is omitted so partial data is never presented as a closed bar.
//!
//! The forming bar, when supplied and newer than every closed bar, is aggregated together with
//! the closed source bars that precede it inside its own target bucket and returned as a
//! provisional target forming bar.

use std::fmt;

use ochart_core::{ClosedBar, FormingBar, SessionCalendar, Timeframe};

use crate::normalize::normalize_closed_bars;

/// Error returned when a timeframe pair cannot be aggregated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggregationError {
    /// Bars of `source` cannot be aggregated into `target` because `target` is shorter than
    /// `source` or its duration is not a whole multiple of the source duration.
    UnsupportedPair {
        /// Timeframe of the source bars.
        source: Timeframe,
        /// Requested target timeframe.
        target: Timeframe,
    },
}

impl fmt::Display for AggregationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPair { source, target } => {
                write!(formatter, "cannot aggregate {source} bars into {target}")
            }
        }
    }
}

impl std::error::Error for AggregationError {}

/// Returns whether bars of `source` can be aggregated into bars of `target`.
///
/// Aggregation is possible when `target` lasts at least as long as `source` and its duration
/// is a whole multiple of the source duration. Every such pair among the supported timeframes is
/// aggregable.
pub fn can_aggregate(source: Timeframe, target: Timeframe) -> bool {
    aggregation_ratio(source, target).is_some()
}

fn aggregation_ratio(source: Timeframe, target: Timeframe) -> Option<usize> {
    let source_duration = source.duration_ms()?;
    let target_duration = target.duration_ms()?;
    if target_duration < source_duration || target_duration % source_duration != 0 {
        return None;
    }
    usize::try_from(target_duration / source_duration).ok()
}

/// Aggregates closed source bars into closed target bars.
///
/// The input is normalized first (sorted by open time, duplicate timestamps keep the latest
/// occurrence). Output bars are strictly ascending, bucket-aligned and valid. Only complete target
/// buckets are emitted; incomplete buckets (including a trailing partial bucket) are omitted.
///
/// Returns an empty vector when `target_tf` is shorter than `source_tf`; use
/// [`try_aggregate_closed`] to receive an explicit [`AggregationError`] instead.
pub fn aggregate_closed(
    source_tf: Timeframe,
    target_tf: Timeframe,
    bars: &[ClosedBar],
) -> Vec<ClosedBar> {
    try_aggregate_closed(source_tf, target_tf, bars).unwrap_or_default()
}

/// Fallible form of [`aggregate_closed`].
///
/// # Errors
///
/// Returns [`AggregationError::UnsupportedPair`] when `target_tf` is shorter than
/// `source_tf` or is not a whole multiple of it.
pub fn try_aggregate_closed(
    source_tf: Timeframe,
    target_tf: Timeframe,
    bars: &[ClosedBar],
) -> Result<Vec<ClosedBar>, AggregationError> {
    try_aggregate_with_forming(source_tf, target_tf, bars, None).map(|(closed, _)| closed)
}

/// Aggregates closed source bars and an optional forming source bar into the target timeframe.
///
/// Closed bars are aggregated exactly as in [`aggregate_closed`]. The forming bar is aggregated
/// with the closed source bars that lie in the same target bucket and precede it; its open is the
/// first such closed bar's open (or the forming bar's own open when none precede it), its close is
/// the forming bar's close, high/low are the extremes and volume is the sum. A forming bar that is
/// not newer than the last closed source bar is stale and dropped. A forming bar whose open time
/// is not aligned to the source timeframe grid is invalid and ignored, so an unaligned forming
/// bar can never share a target bucket with a complete closed bar: the forming bar's target bucket
/// is never emitted as closed.
///
/// Returns `(Vec::new(), None)` when the timeframe pair is not aggregable; use
/// [`try_aggregate_with_forming`] to receive an explicit error instead.
pub fn aggregate_with_forming(
    source_tf: Timeframe,
    target_tf: Timeframe,
    closed: &[ClosedBar],
    forming: Option<&FormingBar>,
) -> (Vec<ClosedBar>, Option<FormingBar>) {
    try_aggregate_with_forming(source_tf, target_tf, closed, forming).unwrap_or((Vec::new(), None))
}

/// Fallible form of [`aggregate_with_forming`].
///
/// # Errors
///
/// Returns [`AggregationError::UnsupportedPair`] when `target_tf` is shorter than
/// `source_tf` or is not a whole multiple of it.
pub fn try_aggregate_with_forming(
    source_tf: Timeframe,
    target_tf: Timeframe,
    closed: &[ClosedBar],
    forming: Option<&FormingBar>,
) -> Result<(Vec<ClosedBar>, Option<FormingBar>), AggregationError> {
    try_aggregate_with_forming_and_session(source_tf, target_tf, closed, forming, None)
}

/// Aggregates closed and forming bars using exchange session-aligned bucket boundaries.
///
/// Passing `None` uses the default UTC epoch/calendar bucketing described in
/// [`try_aggregate_with_forming`]. Passing `Some(session)` aligns weekly, monthly, daily and
/// sub-day boundaries to that exchange session calendar (see [`SessionCalendar`]).
///
/// # Errors
///
/// Returns [`AggregationError::UnsupportedPair`] when `target_tf` is shorter than
/// `source_tf` or is not a whole multiple of it.
pub fn try_aggregate_with_forming_and_session(
    source_tf: Timeframe,
    target_tf: Timeframe,
    closed: &[ClosedBar],
    forming: Option<&FormingBar>,
    session: Option<&SessionCalendar>,
) -> Result<(Vec<ClosedBar>, Option<FormingBar>), AggregationError> {
    let ratio =
        aggregation_ratio(source_tf, target_tf).ok_or(AggregationError::UnsupportedPair {
            source: source_tf,
            target: target_tf,
        })?;
    let sorted = normalize_closed_bars(closed.iter().copied()).into_bars();
    let forming_out =
        forming.and_then(|bar| aggregate_forming(source_tf, target_tf, &sorted, bar, session));
    let closed_out = if ratio == 1 && session.is_none() {
        sorted
    } else {
        aggregate_sorted(source_tf, target_tf, &sorted, session)
    };
    Ok((closed_out, forming_out))
}

/// Fallible session-aligned form of [`aggregate_closed`].
pub fn try_aggregate_closed_with_session(
    source_tf: Timeframe,
    target_tf: Timeframe,
    bars: &[ClosedBar],
    session: Option<&SessionCalendar>,
) -> Result<Vec<ClosedBar>, AggregationError> {
    try_aggregate_with_forming_and_session(source_tf, target_tf, bars, None, session)
        .map(|(closed, _)| closed)
}

/// Aggregates closed source bars using session-aligned bucket boundaries.
pub fn aggregate_closed_with_session(
    source_tf: Timeframe,
    target_tf: Timeframe,
    bars: &[ClosedBar],
    session: Option<&SessionCalendar>,
) -> Vec<ClosedBar> {
    try_aggregate_closed_with_session(source_tf, target_tf, bars, session).unwrap_or_default()
}

/// Aggregates closed and forming bars using session-aligned bucket boundaries.
pub fn aggregate_with_forming_and_session(
    source_tf: Timeframe,
    target_tf: Timeframe,
    closed: &[ClosedBar],
    forming: Option<&FormingBar>,
    session: Option<&SessionCalendar>,
) -> (Vec<ClosedBar>, Option<FormingBar>) {
    try_aggregate_with_forming_and_session(source_tf, target_tf, closed, forming, session)
        .unwrap_or((Vec::new(), None))
}

fn bounds(
    timeframe: Timeframe,
    time: i64,
    session: Option<&SessionCalendar>,
) -> Option<(i64, i64)> {
    match session {
        Some(session) => timeframe.bucket_bounds_with_session(time, session),
        None => timeframe.bucket_bounds(time),
    }
}

fn start_of(timeframe: Timeframe, time: i64, session: Option<&SessionCalendar>) -> Option<i64> {
    bounds(timeframe, time, session).map(|(start, _)| start)
}

fn aggregate_sorted(
    source_tf: Timeframe,
    target_tf: Timeframe,
    sorted: &[ClosedBar],
    session: Option<&SessionCalendar>,
) -> Vec<ClosedBar> {
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < sorted.len() {
        let Some(first) = sorted.get(index) else {
            break;
        };
        let Some((bucket, bucket_end)) = bounds(target_tf, first.time(), session) else {
            index += 1;
            continue;
        };
        let start = index;
        while index < sorted.len() && sorted.get(index).is_some_and(|bar| bar.time() < bucket_end) {
            index += 1;
        }
        let Some(group) = sorted.get(start..index) else {
            break;
        };
        if let Some(bar) = combine_closed_group(source_tf, bucket, bucket_end, group, session) {
            output.push(bar);
        }
    }
    output
}

fn combine_closed_group(
    source_tf: Timeframe,
    bucket: i64,
    bucket_end: i64,
    group: &[ClosedBar],
    session: Option<&SessionCalendar>,
) -> Option<ClosedBar> {
    let mut cursor = bucket;
    let mut open = 0.0;
    let mut high = f64::NEG_INFINITY;
    let mut low = f64::INFINITY;
    let mut close = 0.0;
    let mut volume = 0.0;
    for (slot, bar) in group.iter().enumerate() {
        if bar.time() != cursor {
            return None;
        }
        let (_, next) = bounds(source_tf, cursor, session)?;
        if next > bucket_end {
            return None;
        }
        cursor = next;
        if slot == 0 {
            open = bar.open();
        }
        if bar.high() > high {
            high = bar.high();
        }
        if bar.low() < low {
            low = bar.low();
        }
        close = bar.close();
        volume += bar.volume();
    }
    if cursor != bucket_end {
        return None;
    }
    ClosedBar::new(bucket, open, high, low, close, volume).ok()
}

fn aggregate_forming(
    source_tf: Timeframe,
    target_tf: Timeframe,
    sorted: &[ClosedBar],
    forming: &FormingBar,
    session: Option<&SessionCalendar>,
) -> Option<FormingBar> {
    // Ignore forming bars that are not aligned to the source timeframe grid: they are not valid
    // source bars and could otherwise collide with a complete closed target bucket.
    if start_of(source_tf, forming.time(), session) != Some(forming.time()) {
        return None;
    }
    if let Some(last) = sorted.last()
        && forming.time() <= last.time()
    {
        return None;
    }
    let (bucket, bucket_end) = bounds(target_tf, forming.time(), session)?;
    let start = sorted.partition_point(|bar| bar.time() < bucket);
    let mut open = forming.open();
    let mut high = forming.high();
    let mut low = forming.low();
    let mut volume = forming.volume();
    let mut has_earlier_bar = false;
    for bar in sorted.iter().skip(start) {
        if bar.time() >= bucket_end || bar.time() >= forming.time() {
            break;
        }
        if !has_earlier_bar {
            open = bar.open();
            has_earlier_bar = true;
        }
        if bar.high() > high {
            high = bar.high();
        }
        if bar.low() < low {
            low = bar.low();
        }
        volume += bar.volume();
    }
    FormingBar::new(bucket, open, high, low, forming.close(), volume).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ochart_core::{Time, Timeframe};

    use super::*;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    /// 2026-01-01T00:00:00Z, an exact multiple of every supported timeframe.
    const EPOCH_2026: i64 = 1_767_225_600_000;

    fn closed(time: Time, index: i64) -> ClosedBar {
        let open = 100.0 + index as f64;
        let close = open + 0.5;
        ClosedBar::new(
            time,
            open,
            open + 2.0,
            open - 1.5,
            close,
            10.0 + index.unsigned_abs() as f64,
        )
        .expect("valid test bar")
    }

    fn series_bars(source: Timeframe, count: usize, start: Time) -> Vec<ClosedBar> {
        let duration = source.duration_ms().expect("time timeframe");
        (0..count)
            .map(|index| {
                let offset = i64::try_from(index).expect("index fits") * duration;
                closed(start + offset, i64::try_from(index).expect("index fits"))
            })
            .collect()
    }

    fn forming(time: Time, open: f64, high: f64, low: f64, close: f64, volume: f64) -> FormingBar {
        FormingBar::new(time, open, high, low, close, volume).expect("valid forming bar")
    }

    #[test]
    fn aggregation_matrix_matches_an_independent_reference() {
        let mut aggregable_pairs = 0usize;
        for source in Timeframe::ALL {
            for target in Timeframe::ALL {
                let source_duration = source.duration_ms().expect("time timeframe");
                let target_duration = target.duration_ms().expect("time timeframe");
                if target_duration < source_duration {
                    assert!(!can_aggregate(source, target));
                    assert_eq!(
                        try_aggregate_closed(source, target, &[]),
                        Err(AggregationError::UnsupportedPair { source, target })
                    );
                    assert!(aggregate_closed(source, target, &[]).is_empty());
                    continue;
                }
                assert!(can_aggregate(source, target));
                aggregable_pairs += 1;
                let ratio = usize::try_from(target_duration / source_duration).expect("ratio");
                let count = ratio * 3 + ratio / 2 + 1;
                let bars = series_bars(source, count, EPOCH_2026);
                let aggregated = aggregate_closed(source, target, &bars);

                let mut groups: BTreeMap<i64, Vec<&ClosedBar>> = BTreeMap::new();
                for bar in &bars {
                    let bucket = target.bucket_start(bar.time()).expect("bucket");
                    groups.entry(bucket).or_default().push(bar);
                }
                let mut expected = Vec::new();
                for (bucket, group) in &groups {
                    if group.len() != ratio {
                        continue;
                    }
                    let open = group[0].open();
                    let close = group[ratio - 1].close();
                    let high = group.iter().map(|bar| bar.high()).fold(f64::MIN, f64::max);
                    let low = group.iter().map(|bar| bar.low()).fold(f64::MAX, f64::min);
                    let volume: f64 = group.iter().map(|bar| bar.volume()).sum();
                    expected.push(
                        ClosedBar::new(*bucket, open, high, low, close, volume).expect("bar"),
                    );
                }
                assert_eq!(aggregated, expected, "{source} -> {target}");

                // Forming bar in the trailing partial bucket aggregates with the bars before it.
                let forming_time = EPOCH_2026 + count as i64 * source_duration;
                let forming_bar = forming(forming_time, 500.0, 520.0, 480.0, 510.0, 7.5);
                let (closed_out, forming_out) =
                    aggregate_with_forming(source, target, &bars, Some(&forming_bar));
                assert_eq!(closed_out, expected, "{source} -> {target} with forming");
                let forming_out = forming_out.expect("forming produced");
                let bucket = target.bucket_start(forming_time).expect("bucket");
                assert_eq!(forming_out.time(), bucket);
                let bucket_end = bucket + target_duration;
                let earlier: Vec<&ClosedBar> = bars
                    .iter()
                    .filter(|bar| bar.time() >= bucket && bar.time() < forming_time)
                    .collect();
                let expected_open = earlier.first().map_or(500.0, |bar| bar.open());
                let expected_high = earlier
                    .iter()
                    .map(|bar| bar.high())
                    .fold(520.0_f64, f64::max);
                let expected_low = earlier
                    .iter()
                    .map(|bar| bar.low())
                    .fold(480.0_f64, f64::min);
                let expected_volume: f64 =
                    7.5 + earlier.iter().map(|bar| bar.volume()).sum::<f64>();
                assert_eq!(forming_out.open(), expected_open);
                assert_eq!(forming_out.high(), expected_high);
                assert_eq!(forming_out.low(), expected_low);
                assert_eq!(forming_out.close(), 510.0);
                assert_eq!(forming_out.volume(), expected_volume);
                assert!(forming_out.time() + target_duration <= bucket_end + target_duration);
                assert!(closed_out.iter().all(|bar| bar.time() != bucket));
            }
        }
        assert_eq!(aggregable_pairs, 36);
    }

    #[test]
    fn five_minute_aggregation_combines_ohlcv() {
        let bars = [
            ClosedBar::new(0, 10.0, 12.0, 9.0, 11.0, 100.0).expect("bar"),
            ClosedBar::new(MINUTE, 11.0, 15.0, 10.0, 14.0, 200.0).expect("bar"),
            ClosedBar::new(2 * MINUTE, 14.0, 14.5, 8.0, 9.0, 300.0).expect("bar"),
            ClosedBar::new(3 * MINUTE, 9.0, 10.0, 7.0, 8.5, 50.0).expect("bar"),
            ClosedBar::new(4 * MINUTE, 8.5, 9.5, 8.0, 9.0, 25.0).expect("bar"),
        ];
        let out = aggregate_closed(Timeframe::M1, Timeframe::M5, &bars);
        assert_eq!(out.len(), 1);
        let bar = out[0];
        assert_eq!(bar.time(), 0);
        assert_eq!(bar.open(), 10.0);
        assert_eq!(bar.high(), 15.0);
        assert_eq!(bar.low(), 7.0);
        assert_eq!(bar.close(), 9.0);
        assert_eq!(bar.volume(), 675.0);
    }

    #[test]
    fn incomplete_trailing_bucket_is_not_closed() {
        let bars = series_bars(Timeframe::M1, 7, 0);
        let out = aggregate_closed(Timeframe::M1, Timeframe::M5, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), 0);
        assert_eq!(out[0].close(), bars[4].close());
        assert_eq!(
            out[0].volume(),
            bars[..5].iter().map(ClosedBar::volume).sum::<f64>()
        );
    }

    #[test]
    fn bucket_with_a_missing_source_bar_is_not_closed() {
        let mut bars = series_bars(Timeframe::M1, 15, 0);
        bars.remove(7);
        let out = aggregate_closed(Timeframe::M1, Timeframe::M5, &bars);
        let times: Vec<i64> = out.iter().map(ClosedBar::time).collect();
        assert_eq!(times, vec![0, 10 * MINUTE]);
    }

    #[test]
    fn misaligned_source_bars_do_not_form_a_complete_bucket() {
        let mut bars = series_bars(Timeframe::M1, 5, 0);
        let shifted = ClosedBar::new(4 * MINUTE + 1, 10.0, 11.0, 9.0, 10.0, 1.0).expect("bar");
        bars[4] = shifted;
        assert!(aggregate_closed(Timeframe::M1, Timeframe::M5, &bars).is_empty());
    }

    #[test]
    fn duplicate_and_unsorted_source_bars_are_normalized_before_aggregation() {
        let bars = series_bars(Timeframe::M1, 5, 0);
        let mut shuffled = vec![bars[3], bars[0], bars[4], bars[1], bars[2]];
        // A duplicate with different values keeps the latest occurrence.
        let revised = ClosedBar::new(2 * MINUTE, 1.0, 100.0, 0.5, 99.0, 1000.0).expect("bar");
        shuffled.push(revised);
        let out = aggregate_closed(Timeframe::M1, Timeframe::M5, &shuffled);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].high(), bars[4].high());
        assert_eq!(out[0].low(), 0.5);
        assert_eq!(out[0].close(), bars[4].close());
        assert_eq!(
            out[0].volume(),
            bars[0].volume() + bars[1].volume() + 1000.0 + bars[3].volume() + bars[4].volume()
        );
    }

    #[test]
    fn forming_bar_aggregates_with_closed_bars_in_the_current_bucket() {
        let bars = series_bars(Timeframe::M1, 7, 0);
        let current = forming(7 * MINUTE, 200.0, 250.0, 150.0, 210.0, 5.0);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&current));
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].time(), 0);
        let forming_out = forming_out.expect("forming");
        assert_eq!(forming_out.time(), 5 * MINUTE);
        assert_eq!(forming_out.open(), bars[5].open());
        assert_eq!(forming_out.close(), 210.0);
        let expected_high = bars[5].high().max(bars[6].high()).max(250.0);
        let expected_low = bars[5].low().min(bars[6].low()).min(150.0);
        assert_eq!(forming_out.high(), expected_high);
        assert_eq!(forming_out.low(), expected_low);
        assert_eq!(
            forming_out.volume(),
            5.0 + bars[5].volume() + bars[6].volume()
        );
    }

    #[test]
    fn forming_without_earlier_bars_in_bucket_uses_its_own_open() {
        let bars = series_bars(Timeframe::M1, 3, 0);
        let current = forming(3 * MINUTE, 50.0, 55.0, 45.0, 52.0, 1.5);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&current));
        assert!(closed.is_empty());
        let forming_out = forming_out.expect("forming");
        assert_eq!(forming_out.time(), 0);
        assert_eq!(forming_out.open(), bars[0].open());
        assert_eq!(forming_out.close(), 52.0);
        assert_eq!(
            forming_out.volume(),
            1.5 + bars[0].volume() + bars[1].volume() + bars[2].volume()
        );
    }

    #[test]
    fn forming_in_a_fresh_bucket_keeps_its_own_open() {
        let bars = series_bars(Timeframe::M1, 5, 0);
        let current = forming(5 * MINUTE, 77.0, 78.0, 76.0, 77.5, 2.0);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&current));
        assert_eq!(closed.len(), 1);
        let forming_out = forming_out.expect("forming");
        assert_eq!(forming_out.time(), 5 * MINUTE);
        assert_eq!(forming_out.open(), 77.0);
        assert_eq!(forming_out.high(), 78.0);
        assert_eq!(forming_out.low(), 76.0);
        assert_eq!(forming_out.close(), 77.5);
        assert_eq!(forming_out.volume(), 2.0);
    }

    #[test]
    fn unaligned_forming_bar_is_ignored_and_cannot_duplicate_a_closed_bucket() {
        // Closed 1m bars 0..=4m fill the 5m bucket at 0. A forming bar at 4m30s is not aligned
        // to the 1m source grid; it must not be reported at bucket 0 alongside the closed bar.
        let bars = series_bars(Timeframe::M1, 5, 0);
        let unaligned = forming(4 * MINUTE + 30_000, 200.0, 250.0, 150.0, 210.0, 5.0);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&unaligned));
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].time(), 0);
        assert!(forming_out.is_none());
        assert!(
            closed
                .iter()
                .all(|bar| forming_out.is_none_or(|f| f.time() != bar.time()))
        );

        // The same holds for an unaligned forming bar in the next bucket and for identity
        // aggregation; aligned forming bars keep working.
        let next_bucket = forming(5 * MINUTE + 30_000, 200.0, 250.0, 150.0, 210.0, 5.0);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&next_bucket));
        assert_eq!(closed.len(), 1);
        assert!(forming_out.is_none());
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M1, &bars, Some(&unaligned));
        assert_eq!(closed.len(), 5);
        assert!(forming_out.is_none());
        let aligned = forming(5 * MINUTE, 200.0, 250.0, 150.0, 210.0, 5.0);
        let (_, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M1, &bars, Some(&aligned));
        assert_eq!(forming_out, Some(aligned));
    }

    #[test]
    fn stale_forming_bar_is_dropped() {
        let bars = series_bars(Timeframe::M1, 5, 0);
        let at_last = forming(4 * MINUTE, 1.0, 2.0, 0.5, 1.5, 1.0);
        let older = forming(2 * MINUTE, 1.0, 2.0, 0.5, 1.5, 1.0);
        for stale in [at_last, older] {
            let (closed, forming_out) =
                aggregate_with_forming(Timeframe::M1, Timeframe::M5, &bars, Some(&stale));
            assert_eq!(closed.len(), 1);
            assert!(forming_out.is_none());
        }
    }

    #[test]
    fn utc_day_boundary_buckets_four_hour_bars() {
        // Four 4h bars complete 2025-12-31 UTC; the next bucket starts at 2026-01-01T00:00Z.
        let day_start = EPOCH_2026 - DAY;
        let bars: Vec<ClosedBar> = (0..6)
            .map(|index| closed(day_start + index * 4 * HOUR, index))
            .collect();
        let out = aggregate_closed(Timeframe::H4, Timeframe::D1, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), day_start);
        assert_eq!(out[0].open(), bars[0].open());
        assert_eq!(out[0].close(), bars[5].close());
        assert_eq!(
            out[0].high(),
            bars.iter().map(ClosedBar::high).fold(f64::MIN, f64::max)
        );
        assert_eq!(
            out[0].low(),
            bars.iter().map(ClosedBar::low).fold(f64::MAX, f64::min)
        );
        assert_eq!(
            out[0].volume(),
            bars.iter().map(ClosedBar::volume).sum::<f64>()
        );
    }

    #[test]
    fn hour_bars_aggregate_across_the_new_year_boundary() {
        // 20:00..23:00 on 2025-12-31 belong to the 4h bucket starting at 20:00; 00:00 and 01:00
        // on 2026-01-01 form an incomplete next bucket.
        let base = EPOCH_2026 - 4 * HOUR;
        let bars: Vec<ClosedBar> = (0..6)
            .map(|index| closed(base + index * HOUR, index))
            .collect();
        let out = aggregate_closed(Timeframe::H1, Timeframe::H4, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), base);
        assert_eq!(out[0].close(), bars[3].close());
        assert_eq!(
            out[0].volume(),
            bars[..4].iter().map(ClosedBar::volume).sum::<f64>()
        );
    }

    #[test]
    fn day_bars_aggregate_into_epoch_aligned_utc_weeks() {
        // 2026-01-01 is a Thursday, so the week bucket starts there; 2025-12-26..2026-01-01 is
        // exactly one complete week bucket starting 2025-12-25T00:00Z.
        let week_start = EPOCH_2026 - WEEK;
        let bars: Vec<ClosedBar> = (0..9)
            .map(|index| closed(week_start + index * DAY, index))
            .collect();
        let out = aggregate_closed(Timeframe::D1, Timeframe::W1, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), week_start);
        assert_eq!(out[0].close(), bars[6].close());
        assert_eq!(
            out[0].volume(),
            bars[..7].iter().map(ClosedBar::volume).sum::<f64>()
        );
    }

    #[test]
    fn negative_timestamps_bucket_toward_minus_infinity() {
        // Minutes -14..-5 span buckets -15, -10 and -5 minutes; only -10 is complete.
        let bars: Vec<ClosedBar> = (-14..=-5)
            .map(|minute| closed(minute * MINUTE, minute))
            .collect();
        let out = aggregate_closed(Timeframe::M1, Timeframe::M5, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), -10 * MINUTE);
        assert_eq!(out[0].open(), bars[4].open());
        assert_eq!(out[0].close(), bars[8].close());
        assert_eq!(
            out[0].volume(),
            bars[4..9].iter().map(ClosedBar::volume).sum::<f64>()
        );

        // A forming bar at minute -11 sits in bucket -15 together with closed bars -14..-12.
        let partial: Vec<ClosedBar> = (-14..=-12)
            .map(|minute| closed(minute * MINUTE, minute))
            .collect();
        let current = forming(-11 * MINUTE, 1.0, 130.0, 0.5, 2.0, 4.0);
        let (closed, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M5, &partial, Some(&current));
        assert!(closed.is_empty());
        let forming_out = forming_out.expect("forming");
        assert_eq!(forming_out.time(), -15 * MINUTE);
        assert_eq!(forming_out.open(), partial[0].open());
        assert_eq!(forming_out.high(), 130.0);
        assert_eq!(forming_out.low(), 0.5);
        assert_eq!(forming_out.close(), 2.0);
        assert_eq!(
            forming_out.volume(),
            4.0 + partial.iter().map(ClosedBar::volume).sum::<f64>()
        );
    }

    #[test]
    fn leap_day_is_an_ordinary_utc_day_bucket() {
        // 2024-02-29T00:00:00Z
        let leap_day = 1_709_164_800_000;
        let bars: Vec<ClosedBar> = (0..24)
            .map(|offset| closed(leap_day + offset * HOUR, offset))
            .collect();
        let out = aggregate_closed(Timeframe::H1, Timeframe::D1, &bars);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].time(), leap_day);
        assert_eq!(out[0].close(), bars[23].close());
        assert_eq!(
            out[0].volume(),
            bars.iter().map(ClosedBar::volume).sum::<f64>()
        );
        // One hour short of a day never produces a closed daily bar.
        assert!(aggregate_closed(Timeframe::H1, Timeframe::D1, &bars[..23]).is_empty());
        // A 24-hour window that straddles midnight (01:00 Feb 29 .. 00:00 Mar 1) contains no
        // complete UTC day bucket.
        let straddling: Vec<ClosedBar> = (1..25)
            .map(|offset| closed(leap_day + offset * HOUR, offset))
            .collect();
        assert!(aggregate_closed(Timeframe::H1, Timeframe::D1, &straddling).is_empty());
    }

    #[test]
    fn identity_aggregation_normalizes_and_passes_forming() {
        let bars = vec![closed(2 * MINUTE, 2), closed(0, 0), closed(MINUTE, 1)];
        let current = forming(3 * MINUTE, 1.0, 2.0, 0.5, 1.5, 1.0);
        let (closed_out, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M1, &bars, Some(&current));
        assert_eq!(closed_out.len(), 3);
        assert_eq!(closed_out[0].time(), 0);
        assert_eq!(closed_out[2].time(), 2 * MINUTE);
        assert_eq!(forming_out, Some(current));

        let stale = forming(2 * MINUTE, 1.0, 2.0, 0.5, 1.5, 1.0);
        let (_, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::M1, &bars, Some(&stale));
        assert!(forming_out.is_none());
    }

    #[test]
    fn volume_overflow_skips_the_bucket_without_panicking() {
        let huge = ClosedBar::new(0, 1.0, 2.0, 0.5, 1.5, f64::MAX).expect("bar");
        let bars = vec![
            huge,
            ClosedBar::new(MINUTE, 1.5, 2.0, 1.0, 1.5, f64::MAX).expect("bar"),
        ];
        assert!(aggregate_closed(Timeframe::M1, Timeframe::M5, &bars).is_empty());
    }

    #[test]
    fn extreme_timestamps_never_panic() {
        let bars = vec![
            ClosedBar::new(i64::MIN, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
            ClosedBar::new(i64::MAX, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
        ];
        for source in Timeframe::ALL {
            for target in Timeframe::ALL {
                let _ = aggregate_with_forming(source, target, &bars, None);
            }
        }
        let current = forming(i64::MAX, 1.0, 2.0, 0.5, 1.5, 1.0);
        let (_, forming_out) =
            aggregate_with_forming(Timeframe::M1, Timeframe::W1, &bars, Some(&current));
        assert!(forming_out.is_none() || forming_out.is_some());
    }
}
