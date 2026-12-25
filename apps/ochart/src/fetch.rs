//! Fetch orchestration and chart-ready CSV rendering for the M0 CLI.

use std::fmt;
use std::fmt::Write as _;

use ochart_core::{BarUpdate, ClosedBar, FormingBar, SeriesKey, Time};
use ochart_data::{NormalizationReport, normalize_closed_bars};
use ochart_sdk::{BarSink, DataAdapter, FetchRequest};

/// Error produced while fetching or collecting bars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The adapter rejected the request or failed while producing data.
    Adapter(String),
    /// The adapter emitted an update for a different series than requested.
    ForeignUpdate,
}

impl fmt::Display for FetchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(message) => formatter.write_str(message),
            Self::ForeignUpdate => {
                formatter.write_str("adapter emitted an update for a different series")
            }
        }
    }
}

impl std::error::Error for FetchError {}

/// Fetched, validated and normalized output for one series.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchOutcome {
    series: SeriesKey,
    closed_bars: Vec<ClosedBar>,
    forming_bar: Option<FormingBar>,
    normalization: NormalizationReport,
}

impl FetchOutcome {
    /// The requested series.
    pub const fn series(&self) -> &SeriesKey {
        &self.series
    }

    /// Closed history bars sorted strictly ascending by open time.
    pub fn closed_bars(&self) -> &[ClosedBar] {
        &self.closed_bars
    }

    /// The provisional forming bar, when the adapter emitted one.
    pub const fn forming_bar(&self) -> Option<&FormingBar> {
        self.forming_bar.as_ref()
    }

    /// Counts from the normalization pass over closed bars.
    pub const fn normalization(&self) -> NormalizationReport {
        self.normalization
    }
}

struct CollectingSink {
    series: SeriesKey,
    closed: Vec<ClosedBar>,
    forming: Option<FormingBar>,
    foreign_updates: usize,
}

impl CollectingSink {
    fn new(series: SeriesKey) -> Self {
        Self {
            series,
            closed: Vec::new(),
            forming: None,
            foreign_updates: 0,
        }
    }
}

impl BarSink for CollectingSink {
    fn on_update(&mut self, update: BarUpdate) {
        match update {
            BarUpdate::Closed(series, bar) if series == self.series => self.closed.push(bar),
            BarUpdate::Forming(series, bar) if series == self.series => self.forming = Some(bar),
            BarUpdate::Closed(_, _) | BarUpdate::Forming(_, _) => self.foreign_updates += 1,
        }
    }
}

/// Fetches bars from `adapter`, rejects foreign-series updates and normalizes closed history.
///
/// The forming bar, when present, stays separate from closed history and is never normalized
/// into it.
pub fn fetch_outcome(
    adapter: &dyn DataAdapter,
    series: SeriesKey,
    limit: usize,
    end_time: Option<Time>,
) -> Result<FetchOutcome, FetchError> {
    let mut request = FetchRequest::new(series.clone(), limit);
    if let Some(end_time) = end_time {
        request = request.with_end_time(end_time);
    }

    let mut sink = CollectingSink::new(series.clone());
    adapter
        .fetch(&request, &mut sink)
        .map_err(|error| FetchError::Adapter(error.message().to_owned()))?;
    if sink.foreign_updates > 0 {
        return Err(FetchError::ForeignUpdate);
    }

    let normalized = normalize_closed_bars(sink.closed);
    let normalization = normalized.report();
    let closed_bars = normalized.into_bars();
    Ok(FetchOutcome {
        series,
        closed_bars,
        forming_bar: sink.forming,
        normalization,
    })
}

/// Renders fetched bars as CSV with a header row and a `state` column (`closed` or `forming`).
pub fn render_csv(outcome: &FetchOutcome) -> String {
    let mut output = String::from("time,open,high,low,close,volume,state\n");
    for bar in outcome.closed_bars() {
        let _ = writeln!(
            output,
            "{},{},{},{},{},{},closed",
            bar.time(),
            bar.open(),
            bar.high(),
            bar.low(),
            bar.close(),
            bar.volume()
        );
    }
    if let Some(bar) = outcome.forming_bar() {
        let _ = writeln!(
            output,
            "{},{},{},{},{},{},forming",
            bar.time(),
            bar.open(),
            bar.high(),
            bar.low(),
            bar.close(),
            bar.volume()
        );
    }
    output
}

/// Runs a placeholder fetch for the requested arguments and returns the outcome.
pub fn fetch_placeholder(
    series: SeriesKey,
    limit: usize,
    end_time: Option<Time>,
) -> Result<FetchOutcome, FetchError> {
    let adapter = ochart_adapters::PlaceholderAdapter::new();
    fetch_outcome(&adapter, series, limit, end_time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Timeframe;
    use ochart_sdk::{AdapterDescriptor, AdapterError};

    fn key(symbol: &str) -> SeriesKey {
        SeriesKey::new("DEMO", symbol, Timeframe::M1).expect("valid series")
    }

    #[test]
    fn placeholder_outcome_is_sorted_and_separates_forming_bar() {
        let outcome = fetch_placeholder(key("BTCUSD"), 5, None).expect("fetch succeeds");
        assert_eq!(outcome.closed_bars().len(), 5);
        assert!(outcome.forming_bar().is_some());
        assert_eq!(outcome.normalization().input_bars(), 5);
        assert_eq!(outcome.normalization().output_bars(), 5);
        assert_eq!(outcome.normalization().duplicates_removed(), 0);
        let times: Vec<Time> = outcome.closed_bars().iter().map(ClosedBar::time).collect();
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
        let forming = outcome.forming_bar().expect("forming bar present");
        assert!(forming.time() > *times.last().expect("at least one bar"));
    }

    #[test]
    fn csv_contains_header_closed_rows_and_forming_row() {
        let outcome = fetch_placeholder(key("BTCUSD"), 3, None).expect("fetch succeeds");
        let csv = render_csv(&outcome);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "time,open,high,low,close,volume,state");
        assert_eq!(lines.len(), 5);
        assert!(lines[1..4].iter().all(|line| line.ends_with(",closed")));
        assert!(lines[4].ends_with(",forming"));
        let first_fields: Vec<&str> = lines[1].split(',').collect();
        assert_eq!(first_fields.len(), 7);
        assert_eq!(first_fields[0], outcome.closed_bars()[0].time().to_string());
    }

    #[test]
    fn zero_bars_produces_header_only_csv() {
        let outcome = fetch_placeholder(key("BTCUSD"), 0, None).expect("fetch succeeds");
        assert!(outcome.closed_bars().is_empty());
        assert!(outcome.forming_bar().is_none());
        assert_eq!(
            render_csv(&outcome),
            "time,open,high,low,close,volume,state\n"
        );
    }

    struct WrongSeriesAdapter {
        descriptor: AdapterDescriptor,
    }
    impl DataAdapter for WrongSeriesAdapter {
        fn descriptor(&self) -> &AdapterDescriptor {
            &self.descriptor
        }
        fn fetch(
            &self,
            request: &FetchRequest,
            sink: &mut dyn BarSink,
        ) -> Result<(), AdapterError> {
            let other = SeriesKey::new("OTHER", "ETHUSD", request.series().timeframe())
                .expect("valid foreign series");
            let bar = ClosedBar::new(0, 10.0, 12.0, 8.0, 11.0, 1.0).expect("valid bar");
            sink.on_update(BarUpdate::Closed(other, bar));
            Ok(())
        }
    }

    struct FailingAdapter {
        descriptor: AdapterDescriptor,
    }
    impl DataAdapter for FailingAdapter {
        fn descriptor(&self) -> &AdapterDescriptor {
            &self.descriptor
        }
        fn fetch(
            &self,
            _request: &FetchRequest,
            _sink: &mut dyn BarSink,
        ) -> Result<(), AdapterError> {
            Err(AdapterError::new("provider unavailable"))
        }
    }

    #[test]
    fn foreign_series_updates_are_rejected() {
        let adapter = WrongSeriesAdapter {
            descriptor: AdapterDescriptor::new(
                "wrong",
                "Wrong series adapter",
                ochart_sdk::AdapterCapabilities::new(true, false),
            )
            .expect("valid descriptor"),
        };
        let error = fetch_outcome(&adapter, key("BTCUSD"), 1, None).expect_err("foreign rejected");
        assert_eq!(error, FetchError::ForeignUpdate);
    }

    #[test]
    fn adapter_errors_are_reported() {
        let adapter = FailingAdapter {
            descriptor: AdapterDescriptor::new(
                "failing",
                "Failing adapter",
                ochart_sdk::AdapterCapabilities::new(true, false),
            )
            .expect("valid descriptor"),
        };
        let error = fetch_outcome(&adapter, key("BTCUSD"), 1, None).expect_err("adapter fails");
        assert_eq!(
            error,
            FetchError::Adapter("provider unavailable".to_owned())
        );
    }
}
