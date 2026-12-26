//! Worked example of an external data adapter compiled against the OChart SDK beta.
//!
//! [`CsvAdapter`] implements [`ochart_sdk::DataAdapter`] over a small deterministic synthetic CSV
//! fixture ([`EMBEDDED_FIXTURE`]: 120 one-minute bars for the demo series `CSV:DEMOUSD`).
//! It shows the whole adapter contract without network access, OS calls or async code:
//!
//! * a validated [`AdapterDescriptor`] with capabilities (history only, no forming updates);
//! * strict CSV parsing into [`ClosedBar`] values (finite OHLCV, consistent ranges, strictly
//!   ascending unique timestamps);
//! * UTC bucketing of complete buckets when the caller asks for a higher timeframe;
//! * closed bars emitted in chronological order through [`BarSink::on_update`], never look-ahead:
//!   only bars that close at or before the request cutoff are emitted, and the most recent
//!   `limit` bars are returned.
//!
//! In OChart v1 extensions are Rust crates compiled into the workspace: copy this crate's layout
//! as the starting point for your own adapter and register it in the composition root.
//!
//! ```
//! use example_adapter::CsvAdapter;
//! use ochart_sdk::{BarSink, DataAdapter, FetchRequest};
//!
//! let adapter = CsvAdapter::from_embedded().expect("fixture parses");
//! let series = CsvAdapter::fixture_series().expect("valid series");
//! let mut sink = Vec::new();
//! struct Collect<'a>(&'a mut Vec<ochart_core::BarUpdate>);
//! impl BarSink for Collect<'_> {
//!     fn on_update(&mut self, update: ochart_core::BarUpdate) {
//!         self.0.push(update);
//!     }
//! }
//! adapter
//!     .fetch(&FetchRequest::new(series, 5), &mut Collect(&mut sink))
//!     .expect("fetch succeeds");
//! assert_eq!(sink.len(), 5);
//! ```

#![forbid(unsafe_code)]

use ochart_core::{BarUpdate, ClosedBar, SeriesKey, Time, Timeframe};
use ochart_sdk::{
    AdapterCapabilities, AdapterDescriptor, AdapterError, BarSink, DataAdapter, FetchRequest,
};

/// Stable adapter id reported by the descriptor.
pub const ADAPTER_ID: &str = "example-csv";
/// Venue code of the demo series served by the embedded fixture.
pub const FIXTURE_VENUE: &str = "CSV";
/// Symbol of the demo series served by the embedded fixture.
pub const FIXTURE_SYMBOL: &str = "DEMOUSD";
/// Native timeframe of the rows in the embedded fixture.
pub const FIXTURE_TIMEFRAME: Timeframe = Timeframe::M1;
/// Synthetic CSV fixture embedded at compile time: header `time,open,high,low,close,volume`
/// followed by 120 one-minute bars starting at 2026-01-01T00:00:00Z (epoch milliseconds).
pub const EMBEDDED_FIXTURE: &str = include_str!("../fixtures/sample_ohlcv.csv");

/// Column header required by [`CsvAdapter::from_csv`].
const CSV_HEADER: &str = "time,open,high,low,close,volume";

/// A deterministic, offline [`DataAdapter`] backed by CSV text.
///
/// The adapter serves closed bars only: [`AdapterCapabilities::supports_forming_updates`] is
/// `false` and [`DataAdapter::fetch`] emits [`BarUpdate::Closed`] updates exclusively.
#[derive(Debug, Clone)]
pub struct CsvAdapter {
    descriptor: AdapterDescriptor,
    bars: Vec<ClosedBar>,
}

impl CsvAdapter {
    /// Creates an adapter from the embedded synthetic fixture.
    ///
    /// # Errors
    ///
    /// Returns an [`AdapterError`] if the built-in fixture fails validation (never expected;
    /// covered by unit tests).
    pub fn from_embedded() -> Result<Self, AdapterError> {
        Self::from_csv(EMBEDDED_FIXTURE)
    }

    /// Parses CSV text with the header `time,open,high,low,close,volume` into an adapter.
    ///
    /// Blank lines are ignored. Each data row must have exactly six comma-separated fields:
    /// `time` in UTC epoch milliseconds and finite `open,high,low,close,volume` numbers that form
    /// a valid [`ClosedBar`] (for example `low <= open, close <= high`, non-negative volume).
    /// Timestamps must be strictly ascending and unique.
    ///
    /// # Errors
    ///
    /// Returns an [`AdapterError`] naming the offending line for any malformed or invalid row.
    pub fn from_csv(text: &str) -> Result<Self, AdapterError> {
        let descriptor = AdapterDescriptor::new(
            ADAPTER_ID,
            "Example CSV adapter",
            AdapterCapabilities::new(true, false),
        )?;
        let mut bars: Vec<ClosedBar> = Vec::new();
        let mut header_seen = false;
        for (index, raw_line) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            if !header_seen {
                if line != CSV_HEADER {
                    return Err(AdapterError::new(format!(
                        "line {line_number}: expected header '{CSV_HEADER}', found '{line}'"
                    )));
                }
                header_seen = true;
                continue;
            }
            let bar = parse_row(line, line_number)?;
            if let Some(previous) = bars.last()
                && bar.time() <= previous.time()
            {
                return Err(AdapterError::new(format!(
                    "line {line_number}: timestamp {} is not strictly ascending after {}",
                    bar.time(),
                    previous.time()
                )));
            }
            bars.push(bar);
        }
        if !header_seen {
            return Err(AdapterError::new(format!(
                "missing CSV header '{CSV_HEADER}'"
            )));
        }
        if bars.is_empty() {
            return Err(AdapterError::new("CSV contains no data rows"));
        }
        Ok(Self { descriptor, bars })
    }

    /// The parsed fixture bars in chronological order.
    pub fn bars(&self) -> &[ClosedBar] {
        &self.bars
    }

    /// Number of parsed source bars.
    pub fn len(&self) -> usize {
        self.bars.len()
    }

    /// Whether the adapter holds no bars (never true for adapters built through the constructors).
    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
    }

    /// The demo series key of the embedded fixture: `CSV:DEMOUSD` on `1m`.
    ///
    /// # Errors
    ///
    /// Returns an [`AdapterError`] if the constant series key fails validation.
    pub fn fixture_series() -> Result<SeriesKey, AdapterError> {
        SeriesKey::new(FIXTURE_VENUE, FIXTURE_SYMBOL, FIXTURE_TIMEFRAME)
            .map_err(|error| AdapterError::new(error.to_string()))
    }

    /// Default cutoff used when a request has no explicit end time: the instant the last
    /// fixture bar closes, so every fixture bar is eligible.
    fn default_cutoff(&self) -> Time {
        self.bars
            .last()
            .map(|bar| {
                bar.time()
                    .saturating_add(FIXTURE_TIMEFRAME.duration_ms().unwrap_or(60_000))
            })
            .unwrap_or(0)
    }
}

impl DataAdapter for CsvAdapter {
    fn descriptor(&self) -> &AdapterDescriptor {
        &self.descriptor
    }

    fn fetch(&self, request: &FetchRequest, sink: &mut dyn BarSink) -> Result<(), AdapterError> {
        if request.limit() == 0 || self.bars.is_empty() {
            return Ok(());
        }
        let timeframe = request.series().timeframe();
        let cutoff = request.end_time().unwrap_or_else(|| self.default_cutoff());
        let closed = if timeframe == FIXTURE_TIMEFRAME {
            self.bars
                .iter()
                .filter(|bar| {
                    bar.time()
                        .saturating_add(FIXTURE_TIMEFRAME.duration_ms().unwrap_or(60_000))
                        <= cutoff
                })
                .copied()
                .collect::<Vec<_>>()
        } else {
            aggregate_complete(&self.bars, timeframe, cutoff)?
        };
        let start = closed.len().saturating_sub(request.limit());
        for bar in &closed[start..] {
            sink.on_update(BarUpdate::Closed(request.series().clone(), *bar));
        }
        Ok(())
    }
}

fn parse_row(line: &str, line_number: usize) -> Result<ClosedBar, AdapterError> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() != 6 {
        return Err(AdapterError::new(format!(
            "line {line_number}: expected 6 comma-separated fields, found {}",
            fields.len()
        )));
    }
    let time = fields[0].parse::<i64>().map_err(|_| {
        AdapterError::new(format!(
            "line {line_number}: invalid timestamp '{}'",
            fields[0]
        ))
    })?;
    let mut numbers = [0.0f64; 5];
    for (slot, raw) in numbers.iter_mut().zip(&fields[1..]) {
        *slot = raw.parse::<f64>().map_err(|_| {
            AdapterError::new(format!("line {line_number}: invalid number '{raw}'"))
        })?;
    }
    ClosedBar::new(
        time, numbers[0], numbers[1], numbers[2], numbers[3], numbers[4],
    )
    .map_err(|error| AdapterError::new(format!("line {line_number}: {error}")))
}

/// Aggregates the source bars into complete UTC buckets of `target`.
///
/// Only buckets with exactly the expected number of consecutive source bars that close at or
/// before `cutoff` become closed target bars; incomplete buckets are omitted so no partial data
/// is ever emitted as history.
fn aggregate_complete(
    source: &[ClosedBar],
    target: Timeframe,
    cutoff: Time,
) -> Result<Vec<ClosedBar>, AdapterError> {
    let source_ms = FIXTURE_TIMEFRAME.duration_ms().unwrap_or(60_000);
    let Some(target_ms) = target.duration_ms() else {
        return Err(AdapterError::new(format!(
            "timeframe '{}' is not a whole number of '{}' bars",
            target.code(),
            FIXTURE_TIMEFRAME.code()
        )));
    };
    if target_ms < source_ms || target_ms % source_ms != 0 {
        return Err(AdapterError::new(format!(
            "timeframe '{}' is not a whole number of '{}' bars",
            target.code(),
            FIXTURE_TIMEFRAME.code()
        )));
    }
    let expected = (target_ms / source_ms) as usize;
    let mut result = Vec::new();
    let mut index = 0usize;
    while index < source.len() {
        let bucket_start = target.bucket_start(source[index].time()).ok_or_else(|| {
            AdapterError::new(format!(
                "timestamp {} cannot be bucketed into '{}'",
                source[index].time(),
                target.code()
            ))
        })?;
        let mut end = index;
        while end < source.len()
            && end - index < expected
            && target.bucket_start(source[end].time()) == Some(bucket_start)
        {
            end += 1;
        }
        let complete = end - index == expected
            && source[index].time() == bucket_start
            && source[end - 1].time() == bucket_start + (expected as i64 - 1) * source_ms
            && bucket_start.saturating_add(target_ms) <= cutoff;
        if complete {
            let group = &source[index..end];
            let open = group[0].open();
            let close = group[group.len() - 1].close();
            let high = group.iter().map(ClosedBar::high).fold(f64::MIN, f64::max);
            let low = group.iter().map(ClosedBar::low).fold(f64::MAX, f64::min);
            let volume: f64 = group.iter().map(ClosedBar::volume).sum();
            let bar = ClosedBar::new(bucket_start, open, high, low, close, volume)
                .map_err(|error| AdapterError::new(format!("aggregated bar invalid: {error}")))?;
            result.push(bar);
        }
        index = end;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Collect {
        updates: Vec<BarUpdate>,
    }

    impl Collect {
        fn new() -> Self {
            Self {
                updates: Vec::new(),
            }
        }
    }

    impl BarSink for Collect {
        fn on_update(&mut self, update: BarUpdate) {
            self.updates.push(update);
        }
    }

    fn closed_bars(updates: &[BarUpdate]) -> Vec<&ClosedBar> {
        updates
            .iter()
            .map(|update| match update {
                BarUpdate::Closed(_, bar) => bar,
                BarUpdate::Forming(..) => panic!("the example adapter must only emit closed bars"),
            })
            .collect()
    }

    #[test]
    fn embedded_fixture_parses_strictly_ascending() {
        let adapter = CsvAdapter::from_embedded().expect("embedded fixture parses");
        assert_eq!(adapter.descriptor().id(), ADAPTER_ID);
        assert_eq!(adapter.descriptor().contract_version(), 1);
        assert!(adapter.descriptor().capabilities().supports_history());
        assert!(
            !adapter
                .descriptor()
                .capabilities()
                .supports_forming_updates()
        );
        assert_eq!(adapter.len(), 120);
        assert!(!adapter.is_empty());
        let bars = adapter.bars();
        assert_eq!(bars[0].time(), 1_767_225_600_000);
        for pair in bars.windows(2) {
            assert!(pair[1].time() > pair[0].time());
            assert_eq!(pair[1].time() - pair[0].time(), 60_000);
        }
        for bar in bars {
            assert!(bar.high() >= bar.open().max(bar.close()));
            assert!(bar.low() <= bar.open().min(bar.close()));
            assert!(bar.volume() > 0.0);
        }
    }

    #[test]
    fn fetch_returns_the_most_recent_closed_bars_in_order() {
        let adapter = CsvAdapter::from_embedded().expect("fixture");
        let series = CsvAdapter::fixture_series().expect("series");
        let mut sink = Collect::new();
        adapter
            .fetch(&FetchRequest::new(series.clone(), 5), &mut sink)
            .expect("fetch succeeds");
        let bars = closed_bars(&sink.updates);
        assert_eq!(bars.len(), 5);
        assert!(sink.updates.iter().all(|update| update.series() == &series));
        assert!(sink.updates.iter().all(|update| !update.is_forming()));
        let all = adapter.bars();
        assert_eq!(bars, all[all.len() - 5..].iter().collect::<Vec<_>>());
        for pair in bars.windows(2) {
            assert!(pair[1].time() > pair[0].time());
        }
    }

    #[test]
    fn limit_is_capped_and_zero_emits_nothing() {
        let adapter = CsvAdapter::from_embedded().expect("fixture");
        let series = CsvAdapter::fixture_series().expect("series");
        let mut sink = Collect::new();
        adapter
            .fetch(&FetchRequest::new(series.clone(), 10_000), &mut sink)
            .expect("fetch succeeds");
        assert_eq!(sink.updates.len(), 120);

        let mut empty = Collect::new();
        adapter
            .fetch(&FetchRequest::new(series, 0), &mut empty)
            .expect("fetch succeeds");
        assert!(empty.updates.is_empty());
    }

    #[test]
    fn end_time_cutoff_excludes_bars_that_are_not_closed_yet() {
        let adapter = CsvAdapter::from_embedded().expect("fixture");
        let series = CsvAdapter::fixture_series().expect("series");
        let first_close = adapter.bars()[0].time() + 60_000;
        let request = FetchRequest::new(series.clone(), 100).with_end_time(first_close);
        let mut sink = Collect::new();
        adapter.fetch(&request, &mut sink).expect("fetch succeeds");
        let bars = closed_bars(&sink.updates);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].time(), adapter.bars()[0].time());

        // One millisecond before the first bar closes, nothing is closed yet.
        let request = FetchRequest::new(series, 100).with_end_time(first_close - 1);
        let mut sink = Collect::new();
        adapter.fetch(&request, &mut sink).expect("fetch succeeds");
        assert!(sink.updates.is_empty());
    }

    #[test]
    fn higher_timeframes_aggregate_complete_utc_buckets_only() {
        let adapter = CsvAdapter::from_embedded().expect("fixture");
        let five_minute =
            SeriesKey::new(FIXTURE_VENUE, FIXTURE_SYMBOL, Timeframe::M5).expect("key");
        let mut sink = Collect::new();
        adapter
            .fetch(&FetchRequest::new(five_minute.clone(), 1_000), &mut sink)
            .expect("fetch succeeds");
        let bars = closed_bars(&sink.updates);
        assert_eq!(bars.len(), 24);
        assert_eq!(bars[0].time(), adapter.bars()[0].time());
        let first_five = &adapter.bars()[..5];
        assert_eq!(bars[0].open(), first_five[0].open());
        assert_eq!(bars[0].close(), first_five[4].close());
        assert_eq!(
            bars[0].high(),
            first_five
                .iter()
                .map(ClosedBar::high)
                .fold(f64::MIN, f64::max)
        );
        assert_eq!(
            bars[0].low(),
            first_five
                .iter()
                .map(ClosedBar::low)
                .fold(f64::MAX, f64::min)
        );
        let expected_volume: f64 = first_five.iter().map(ClosedBar::volume).sum();
        assert!((bars[0].volume() - expected_volume).abs() < 1e-9);

        // A cutoff in the middle of the second 5m bucket keeps only the completed first bucket.
        let cutoff = adapter.bars()[0].time() + 7 * 60_000;
        let mut partial = Collect::new();
        adapter
            .fetch(
                &FetchRequest::new(five_minute, 1_000).with_end_time(cutoff),
                &mut partial,
            )
            .expect("fetch succeeds");
        assert_eq!(closed_bars(&partial.updates).len(), 1);
    }

    #[test]
    fn higher_timeframes_cover_every_supported_bucket_size() {
        let adapter = CsvAdapter::from_embedded().expect("fixture");
        let expected = [
            (Timeframe::M1, 120usize),
            (Timeframe::M5, 24),
            (Timeframe::M15, 8),
            (Timeframe::M30, 4),
            (Timeframe::H1, 2),
            (Timeframe::H4, 0),
            (Timeframe::D1, 0),
            (Timeframe::W1, 0),
        ];
        for (timeframe, count) in expected {
            let series = SeriesKey::new(FIXTURE_VENUE, FIXTURE_SYMBOL, timeframe).expect("key");
            let mut sink = Collect::new();
            adapter
                .fetch(&FetchRequest::new(series, 1_000), &mut sink)
                .expect("fetch succeeds");
            let bars = closed_bars(&sink.updates);
            assert_eq!(
                bars.len(),
                count,
                "unexpected bucket count for {}",
                timeframe.code()
            );
            for bar in bars {
                assert_eq!(target_bucket(bar.time(), timeframe), Some(bar.time()));
                assert!(
                    bar.time() + timeframe.duration_ms().expect("time timeframe")
                        <= adapter.default_cutoff()
                );
            }
        }
    }

    fn target_bucket(time: i64, timeframe: Timeframe) -> Option<i64> {
        timeframe.bucket_start(time)
    }

    #[test]
    fn malformed_csv_is_rejected_with_a_line_number() {
        let bad_header = "timestamp,open,high,low,close,volume\n1,10,11,9,10,1\n";
        let error = CsvAdapter::from_csv(bad_header).expect_err("wrong header");
        assert!(error.message().contains("line 1"), "{}", error.message());

        let short_row = "time,open,high,low,close,volume\n1,10,11,9,10\n";
        let error = CsvAdapter::from_csv(short_row).expect_err("short row");
        assert!(error.message().contains("line 2"), "{}", error.message());

        let bad_number = "time,open,high,low,close,volume\n1,10,11,9,abc,1\n";
        let error = CsvAdapter::from_csv(bad_number).expect_err("bad number");
        assert!(error.message().contains("line 2"), "{}", error.message());

        let inconsistent = "time,open,high,low,close,volume\n1,10,9,11,10,1\n";
        let error = CsvAdapter::from_csv(inconsistent).expect_err("high below low");
        assert!(error.message().contains("line 2"), "{}", error.message());

        let duplicate = "time,open,high,low,close,volume\n1,10,11,9,10,1\n1,10,11,9,10,1\n";
        let error = CsvAdapter::from_csv(duplicate).expect_err("duplicate timestamp");
        assert!(error.message().contains("line 3"), "{}", error.message());

        let header_only = "time,open,high,low,close,volume\n";
        let error = CsvAdapter::from_csv(header_only).expect_err("no data rows");
        assert!(
            error.message().contains("no data rows"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn blank_lines_are_ignored() {
        let text = "\ntime,open,high,low,close,volume\n\n0,10,11,9,10,1\n60000,10,12,9,11,2\n\n";
        let adapter = CsvAdapter::from_csv(text).expect("valid csv");
        assert_eq!(adapter.len(), 2);
        assert_eq!(adapter.bars()[1].close(), 11.0);
    }
}
