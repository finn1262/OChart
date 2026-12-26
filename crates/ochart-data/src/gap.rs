//! Gap detection and history merge policy for refetch and recovery.
//!
//! Closed history is never silently rewritten: every merge reports bars that were added,
//! overlapping bars that were identical, and overlapping timestamps whose values differed
//! (conflicts). Callers choose how conflicts are resolved through [`MergePolicy`].

use ochart_core::{ClosedBar, Time, Timeframe};

use crate::normalize::normalize_closed_bars;

/// A run of missing bars between two consecutive closed bars of a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// Open time of the first missing bar (one timeframe after the preceding bar).
    pub start_time: Time,
    /// Open time of the last missing bar (inclusive).
    pub end_time: Time,
    /// Number of missing bar slots in the gap; always at least one.
    pub missing_bars: u64,
}

/// Detects missing bars in closed history for `timeframe`.
///
/// The input is normalized first (sorted, duplicate timestamps keep the latest occurrence), so
/// unsorted or duplicated input never produces spurious gaps. A gap is reported between each pair
/// of consecutive bars whose open-time difference exceeds one timeframe. Timestamps are assumed to
/// be aligned to the timeframe grid; for a misaligned pair the count is the number of whole
/// timeframe slots that fit strictly between the two bars. Leading gaps before the first bar and
/// trailing gaps after the last bar cannot be inferred from the data and are not reported.
pub fn detect_gaps(bars: &[ClosedBar], timeframe: Timeframe) -> Vec<Gap> {
    let sorted = normalize_closed_bars(bars.iter().copied()).into_bars();
    let Some(duration_ms) = timeframe.duration_ms() else {
        return Vec::new();
    };
    let duration = i128::from(duration_ms);
    let mut gaps = Vec::new();
    for pair in sorted.windows(2) {
        let Some((previous, next)) = pair.first().zip(pair.get(1)) else {
            continue;
        };
        let delta = i128::from(next.time()) - i128::from(previous.time());
        if delta <= duration {
            continue;
        }
        let missing = (delta - 1) / duration;
        let Ok(start_time) = i64::try_from(i128::from(previous.time()) + duration) else {
            continue;
        };
        let Ok(end_time) = i64::try_from(i128::from(previous.time()) + missing * duration) else {
            continue;
        };
        gaps.push(Gap {
            start_time,
            end_time,
            missing_bars: u64::try_from(missing).unwrap_or(u64::MAX),
        });
    }
    gaps
}

/// How [`merge_history`] resolves a timestamp that exists in both inputs with different values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergePolicy {
    /// Keep the existing closed bar; the fetched bar is reported as a conflict but discarded.
    #[default]
    KeepExisting,
    /// Replace the existing closed bar with the fetched bar; the rewrite is reported as a
    /// conflict and counted in [`MergeReport::resolved_with_fetched`].
    PreferFetched,
    /// If any conflict exists, apply nothing: the report holds the normalized existing history
    /// unchanged, marks `rejected` and lists every conflict. Without conflicts the merge applies
    /// normally.
    RejectConflicts,
}

/// An overlapping timestamp whose existing and fetched closed bars differ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MergeConflict {
    /// Shared open time of the two bars.
    pub time: Time,
    /// Closed bar already stored.
    pub existing: ClosedBar,
    /// Closed bar supplied by the fetch.
    pub fetched: ClosedBar,
}

/// Result of merging fetched history into existing closed history.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeReport {
    /// Merged closed history: strictly ascending, unique timestamps.
    ///
    /// When [`MergePolicy::RejectConflicts`] rejects the merge, this is the normalized existing
    /// history unchanged.
    pub bars: Vec<ClosedBar>,
    /// Timestamps present only in the fetched input that were added to the result.
    pub added: usize,
    /// Overlapping timestamps whose bars were identical.
    pub unchanged: usize,
    /// Overlapping timestamps whose bars differed.
    pub conflicts: Vec<MergeConflict>,
    /// Conflicts resolved in favour of the fetched bar (always zero unless
    /// [`MergePolicy::PreferFetched`] was used).
    pub resolved_with_fetched: usize,
    /// Duplicate timestamps removed while normalizing the existing input (latest kept).
    pub duplicates_in_existing: usize,
    /// Duplicate timestamps removed while normalizing the fetched input (latest kept).
    pub duplicates_in_fetched: usize,
    /// True when [`MergePolicy::RejectConflicts`] refused the merge because conflicts existed.
    pub rejected: bool,
}

impl MergeReport {
    /// Returns whether any overlapping timestamp had different values.
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

/// Merges `fetched` closed bars into `existing` closed history under `policy`.
///
/// Both inputs are normalized first (sorted; duplicate timestamps keep the latest occurrence).
/// Fetched timestamps not present in existing history are always added - including timestamps
/// older than the newest existing bar, which is how gaps are filled. Overlapping identical bars
/// are kept once. Overlapping bars with different values are conflicts and are never rewritten
/// silently: they are listed in [`MergeReport::conflicts`] and resolved according to `policy`.
pub fn merge_history(
    existing: &[ClosedBar],
    fetched: &[ClosedBar],
    policy: MergePolicy,
) -> MergeReport {
    let existing_norm = normalize_closed_bars(existing.iter().copied());
    let fetched_norm = normalize_closed_bars(fetched.iter().copied());
    let duplicates_in_existing = existing_norm.report().duplicates_removed();
    let duplicates_in_fetched = fetched_norm.report().duplicates_removed();
    let existing_bars = existing_norm.into_bars();
    let fetched_bars = fetched_norm.into_bars();

    if policy == MergePolicy::RejectConflicts {
        let conflicts = collect_conflicts(&existing_bars, &fetched_bars);
        if !conflicts.is_empty() {
            return MergeReport {
                bars: existing_bars,
                added: 0,
                unchanged: 0,
                conflicts,
                resolved_with_fetched: 0,
                duplicates_in_existing,
                duplicates_in_fetched,
                rejected: true,
            };
        }
    }

    let mut merged = Vec::with_capacity(existing_bars.len() + fetched_bars.len());
    let mut conflicts = Vec::new();
    let mut added = 0usize;
    let mut unchanged = 0usize;
    let mut resolved_with_fetched = 0usize;
    let mut existing_index = 0usize;
    let mut fetched_index = 0usize;
    while existing_index < existing_bars.len() && fetched_index < fetched_bars.len() {
        let Some(existing_bar) = existing_bars.get(existing_index).copied() else {
            break;
        };
        let Some(fetched_bar) = fetched_bars.get(fetched_index).copied() else {
            break;
        };
        if existing_bar.time() < fetched_bar.time() {
            merged.push(existing_bar);
            existing_index += 1;
        } else if fetched_bar.time() < existing_bar.time() {
            merged.push(fetched_bar);
            fetched_index += 1;
            added += 1;
        } else {
            if existing_bar == fetched_bar {
                merged.push(existing_bar);
                unchanged += 1;
            } else {
                conflicts.push(MergeConflict {
                    time: existing_bar.time(),
                    existing: existing_bar,
                    fetched: fetched_bar,
                });
                if policy == MergePolicy::PreferFetched {
                    merged.push(fetched_bar);
                    resolved_with_fetched += 1;
                } else {
                    merged.push(existing_bar);
                }
            }
            existing_index += 1;
            fetched_index += 1;
        }
    }
    for bar in existing_bars.iter().skip(existing_index) {
        merged.push(*bar);
    }
    for bar in fetched_bars.iter().skip(fetched_index) {
        merged.push(*bar);
        added += 1;
    }
    MergeReport {
        bars: merged,
        added,
        unchanged,
        conflicts,
        resolved_with_fetched,
        duplicates_in_existing,
        duplicates_in_fetched,
        rejected: false,
    }
}

fn collect_conflicts(existing: &[ClosedBar], fetched: &[ClosedBar]) -> Vec<MergeConflict> {
    let mut conflicts = Vec::new();
    let mut existing_index = 0usize;
    let mut fetched_index = 0usize;
    while existing_index < existing.len() && fetched_index < fetched.len() {
        let Some(existing_bar) = existing.get(existing_index).copied() else {
            break;
        };
        let Some(fetched_bar) = fetched.get(fetched_index).copied() else {
            break;
        };
        if existing_bar.time() < fetched_bar.time() {
            existing_index += 1;
        } else if fetched_bar.time() < existing_bar.time() {
            fetched_index += 1;
        } else {
            if existing_bar != fetched_bar {
                conflicts.push(MergeConflict {
                    time: existing_bar.time(),
                    existing: existing_bar,
                    fetched: fetched_bar,
                });
            }
            existing_index += 1;
            fetched_index += 1;
        }
    }
    conflicts
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Time = 60_000;

    fn bar(minute: i64, close: f64) -> ClosedBar {
        ClosedBar::new(
            minute * MINUTE,
            close,
            close + 1.0,
            close - 1.0,
            close,
            10.0,
        )
        .expect("valid bar")
    }

    #[test]
    fn contiguous_history_has_no_gaps() {
        let bars: Vec<ClosedBar> = (0..10).map(|minute| bar(minute, 100.0)).collect();
        assert!(detect_gaps(&bars, Timeframe::M1).is_empty());
        assert!(detect_gaps(&[], Timeframe::M1).is_empty());
        assert!(detect_gaps(&bars[..1], Timeframe::M1).is_empty());
    }

    #[test]
    fn single_and_multiple_missing_bars_are_reported() {
        let bars = vec![
            bar(0, 100.0),
            bar(1, 100.0),
            // minutes 2, 3 missing
            bar(4, 100.0),
            bar(5, 100.0),
            // minutes 6..9 missing
            bar(10, 100.0),
        ];
        let gaps = detect_gaps(&bars, Timeframe::M1);
        assert_eq!(
            gaps,
            vec![
                Gap {
                    start_time: 2 * MINUTE,
                    end_time: 3 * MINUTE,
                    missing_bars: 2,
                },
                Gap {
                    start_time: 6 * MINUTE,
                    end_time: 9 * MINUTE,
                    missing_bars: 4,
                },
            ]
        );
    }

    #[test]
    fn gaps_respect_the_timeframe() {
        let bars = vec![bar(0, 100.0), bar(15, 100.0)];
        let gaps = detect_gaps(&bars, Timeframe::M5);
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].start_time, 5 * MINUTE);
        assert_eq!(gaps[0].end_time, 10 * MINUTE);
        assert_eq!(gaps[0].missing_bars, 2);
    }

    #[test]
    fn unsorted_and_duplicate_bars_are_normalized_before_gap_detection() {
        let bars = vec![
            bar(4, 100.0),
            bar(0, 100.0),
            bar(1, 100.0),
            bar(1, 100.0),
            bar(3, 100.0),
            bar(6, 100.0),
        ];
        let gaps = detect_gaps(&bars, Timeframe::M1);
        assert_eq!(gaps.len(), 2);
        assert_eq!(gaps[0].start_time, 2 * MINUTE);
        assert_eq!(gaps[0].missing_bars, 1);
        assert_eq!(gaps[1].start_time, 5 * MINUTE);
        assert_eq!(gaps[1].missing_bars, 1);
    }

    #[test]
    fn negative_timestamps_and_extreme_times_never_panic() {
        let bars = vec![bar(-10, 100.0), bar(-5, 100.0), bar(-4, 100.0)];
        let gaps = detect_gaps(&bars, Timeframe::M1);
        assert_eq!(
            gaps,
            vec![Gap {
                start_time: -9 * MINUTE,
                end_time: -6 * MINUTE,
                missing_bars: 4,
            }]
        );
        let extreme = vec![
            ClosedBar::new(i64::MIN, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
            ClosedBar::new(i64::MAX, 1.0, 2.0, 0.5, 1.5, 1.0).expect("bar"),
        ];
        for timeframe in Timeframe::ALL {
            let gaps = detect_gaps(&extreme, timeframe);
            assert_eq!(gaps.len(), 1);
            assert!(gaps[0].missing_bars > 0);
        }
    }

    #[test]
    fn merge_fills_gaps_and_appends_newer_bars() {
        let existing = vec![bar(0, 100.0), bar(1, 100.0), bar(4, 100.0)];
        let fetched = vec![
            bar(1, 100.0),
            bar(2, 100.0),
            bar(3, 100.0),
            bar(4, 100.0),
            bar(5, 100.0),
        ];
        let report = merge_history(&existing, &fetched, MergePolicy::KeepExisting);
        assert!(!report.rejected);
        assert!(!report.has_conflicts());
        assert_eq!(report.added, 3);
        assert_eq!(report.unchanged, 2);
        assert_eq!(report.resolved_with_fetched, 0);
        assert_eq!(report.conflicts, Vec::new());
        let times: Vec<i64> = report.bars.iter().map(|bar| bar.time() / MINUTE).collect();
        assert_eq!(times, vec![0, 1, 2, 3, 4, 5]);
        assert!(detect_gaps(&report.bars, Timeframe::M1).is_empty());
    }

    #[test]
    fn fetched_older_bars_not_present_in_existing_are_added() {
        let existing = vec![bar(5, 100.0), bar(6, 100.0)];
        let fetched = vec![bar(0, 100.0), bar(1, 100.0)];
        let report = merge_history(&existing, &fetched, MergePolicy::KeepExisting);
        assert_eq!(report.added, 2);
        let times: Vec<i64> = report.bars.iter().map(|bar| bar.time() / MINUTE).collect();
        assert_eq!(times, vec![0, 1, 5, 6]);
    }

    #[test]
    fn conflict_keeps_existing_and_reports_it() {
        let existing = vec![bar(0, 100.0), bar(1, 100.0)];
        let fetched = vec![bar(1, 200.0), bar(2, 100.0)];
        let report = merge_history(&existing, &fetched, MergePolicy::KeepExisting);
        assert_eq!(report.conflicts.len(), 1);
        assert!(report.has_conflicts());
        assert_eq!(report.conflicts[0].time, MINUTE);
        assert_eq!(report.conflicts[0].existing.close(), 100.0);
        assert_eq!(report.conflicts[0].fetched.close(), 200.0);
        assert_eq!(report.resolved_with_fetched, 0);
        assert_eq!(report.added, 1);
        assert_eq!(report.bars[1].close(), 100.0);
    }

    #[test]
    fn prefer_fetched_rewrites_conflicts_visibly() {
        let existing = vec![bar(0, 100.0), bar(1, 100.0)];
        let fetched = vec![bar(1, 200.0), bar(2, 100.0)];
        let report = merge_history(&existing, &fetched, MergePolicy::PreferFetched);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.resolved_with_fetched, 1);
        assert_eq!(report.unchanged, 0);
        assert_eq!(report.added, 1);
        assert_eq!(report.bars[1].close(), 200.0);
        let times: Vec<i64> = report.bars.iter().map(|bar| bar.time() / MINUTE).collect();
        assert_eq!(times, vec![0, 1, 2]);
    }

    #[test]
    fn reject_conflicts_is_atomic() {
        let existing = vec![bar(0, 100.0), bar(1, 100.0)];
        let fetched = vec![bar(1, 200.0), bar(2, 100.0), bar(3, 100.0)];
        let report = merge_history(&existing, &fetched, MergePolicy::RejectConflicts);
        assert!(report.rejected);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.added, 0);
        assert_eq!(report.bars, existing);

        // Without conflicts the same policy applies the merge normally.
        let clean = vec![bar(1, 100.0), bar(2, 100.0)];
        let report = merge_history(&existing, &clean, MergePolicy::RejectConflicts);
        assert!(!report.rejected);
        assert_eq!(report.added, 1);
        assert_eq!(report.unchanged, 1);
        assert_eq!(report.bars.len(), 3);
    }

    #[test]
    fn duplicates_within_each_input_are_normalized_and_counted() {
        let existing = vec![bar(0, 100.0), bar(0, 101.0), bar(1, 100.0)];
        let fetched = vec![bar(1, 100.0), bar(2, 100.0), bar(2, 102.0)];
        let report = merge_history(&existing, &fetched, MergePolicy::KeepExisting);
        assert_eq!(report.duplicates_in_existing, 1);
        assert_eq!(report.duplicates_in_fetched, 1);
        // Existing duplicate keeps the latest occurrence (101.0), which conflicts with the
        // earlier fetched bar for the same timestamp? No: fetched bar 1 is unchanged, bar 0 is
        // only in existing and bar 2 is only in fetched.
        assert!(!report.has_conflicts());
        assert_eq!(report.bars[0].close(), 101.0);
        assert_eq!(report.bars[2].close(), 102.0);
        assert_eq!(report.added, 1);
        assert_eq!(report.unchanged, 1);
    }

    #[test]
    fn empty_inputs_are_handled() {
        let report = merge_history(&[], &[], MergePolicy::KeepExisting);
        assert!(report.bars.is_empty());
        assert_eq!(report.added, 0);
        let fetched = vec![bar(0, 100.0)];
        let report = merge_history(&[], &fetched, MergePolicy::RejectConflicts);
        assert!(!report.rejected);
        assert_eq!(report.bars, fetched);
        let report = merge_history(&fetched, &[], MergePolicy::PreferFetched);
        assert_eq!(report.bars, fetched);
        assert_eq!(report.added, 0);
    }
}
