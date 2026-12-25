use std::collections::BTreeMap;

use ochart_core::{ClosedBar, Time};

/// Counts describing one normalization pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizationReport {
    input_bars: usize,
    output_bars: usize,
    duplicates_removed: usize,
}

impl NormalizationReport {
    /// Number of bars supplied to normalization.
    pub const fn input_bars(&self) -> usize {
        self.input_bars
    }

    /// Number of bars in the normalized result.
    pub const fn output_bars(&self) -> usize {
        self.output_bars
    }

    /// Number of duplicate timestamps removed (latest occurrence kept).
    pub const fn duplicates_removed(&self) -> usize {
        self.duplicates_removed
    }
}

/// Closed bars sorted strictly ascending by open time, plus the normalization report.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedHistory {
    bars: Vec<ClosedBar>,
    report: NormalizationReport,
}

impl NormalizedHistory {
    /// The normalized bars in strictly ascending open-time order.
    pub fn bars(&self) -> &[ClosedBar] {
        &self.bars
    }

    /// Counts from the normalization pass.
    pub const fn report(&self) -> NormalizationReport {
        self.report
    }

    /// Consumes the history and returns its bars.
    pub fn into_bars(self) -> Vec<ClosedBar> {
        self.bars
    }
}

/// Sorts closed bars by open time and keeps only the latest bar for duplicate timestamps.
///
/// When the same open time appears more than once, the bar appearing later in the input wins
/// because it is the newer revision. The result is deterministic and contains strictly ascending
/// open times.
pub fn normalize_closed_bars(bars: impl IntoIterator<Item = ClosedBar>) -> NormalizedHistory {
    let mut input_bars = 0usize;
    let mut by_time: BTreeMap<Time, ClosedBar> = BTreeMap::new();
    for bar in bars {
        input_bars += 1;
        by_time.insert(bar.time(), bar);
    }
    let output_bars = by_time.len();
    let duplicates_removed = input_bars - output_bars;
    let bars: Vec<ClosedBar> = by_time.into_values().collect();
    NormalizedHistory {
        bars,
        report: NormalizationReport {
            input_bars,
            output_bars,
            duplicates_removed,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: Time, close: f64) -> ClosedBar {
        ClosedBar::new(time, close, close + 1.0, close - 1.0, close, 10.0).expect("valid test bar")
    }

    #[test]
    fn empty_input_yields_empty_history() {
        let history = normalize_closed_bars(Vec::new());
        assert!(history.bars().is_empty());
        assert_eq!(history.report().input_bars(), 0);
        assert_eq!(history.report().output_bars(), 0);
        assert_eq!(history.report().duplicates_removed(), 0);
    }

    #[test]
    fn out_of_order_bars_are_sorted_by_open_time() {
        let history = normalize_closed_bars([bar(2_000, 20.0), bar(1_000, 10.0), bar(3_000, 30.0)]);
        let times: Vec<Time> = history.bars().iter().map(ClosedBar::time).collect();
        assert_eq!(times, vec![1_000, 2_000, 3_000]);
        assert_eq!(history.report().input_bars(), 3);
        assert_eq!(history.report().output_bars(), 3);
        assert_eq!(history.report().duplicates_removed(), 0);
    }

    #[test]
    fn duplicate_timestamps_keep_the_latest_bar() {
        let history = normalize_closed_bars([
            bar(1_000, 10.0),
            bar(2_000, 20.0),
            bar(1_000, 15.0),
            bar(1_000, 18.0),
        ]);
        assert_eq!(history.bars().len(), 2);
        assert_eq!(history.bars()[0].time(), 1_000);
        assert_eq!(history.bars()[0].close(), 18.0);
        assert_eq!(history.bars()[1].close(), 20.0);
        assert_eq!(history.report().input_bars(), 4);
        assert_eq!(history.report().output_bars(), 2);
        assert_eq!(history.report().duplicates_removed(), 2);
    }

    #[test]
    fn normalization_is_stable_regardless_of_distinct_order() {
        let first = normalize_closed_bars([bar(3_000, 30.0), bar(1_000, 10.0), bar(2_000, 20.0)]);
        let second = normalize_closed_bars([bar(1_000, 10.0), bar(2_000, 20.0), bar(3_000, 30.0)]);
        assert_eq!(first.bars(), second.bars());
    }

    #[test]
    fn normalized_history_can_be_consumed_into_bars() {
        let history = normalize_closed_bars([bar(1_000, 10.0)]);
        let bars = history.into_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].time(), 1_000);
    }
}
