//! Streaming CSV and JSON OHLCV import.
//!
//! [`import_reader`], [`import_csv`] and [`import_json`] parse untrusted OHLCV text from any
//! [`Read`] source row by row without loading the whole input into memory. They support header
//! detection, common column aliases, explicit column mapping, timestamp unit auto-detection
//! (seconds, milliseconds, microseconds and ISO-8601 date/time strings) with explicit override,
//! duplicate timestamp policies, cooperative cancellation through [`CancelFlag`], a validation
//! report and explicit bounds on rows, bytes, line length and recorded skip details.
//!
//! Accepted input shapes:
//!
//! - **CSV**: comma, semicolon or tab delimited records with an optional UTF-8 BOM, RFC 4180
//!   quoting, an optional header row (detected by alias names) and optional trailing columns.
//!   Headerless files use the fixed positional order `time, open, high, low, close, volume`.
//! - **JSON**: a top-level array of rows, or a top-level object containing an array field (other
//!   fields are ignored). Each row is either an object keyed by column name or an array of values;
//!   a leading array of header names is recognised. Object keys are matched by alias or by
//!   [`ColumnMap`].
//!
//! Every data row is validated: invalid timestamps, unparsable numbers and bars that violate the
//! [`ClosedBar`] invariants are skipped and reported in [`ImportReport::rows_skipped`] with
//! their line number and reason. Accepted bars are returned sorted by open time.

mod csv;
mod dataset;
mod fields;
mod json;

pub use dataset::{
    DATASET_SCHEMA_VERSION, DatasetError, DatasetMetadata, SavedDataset, load_dataset,
    read_dataset_metadata, save_imported_dataset,
};

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read};

use ochart_core::{BarError, ClosedBar, Time};

use crate::cancel::CancelFlag;
use fields::{
    detect_timestamp_unit, parse_number, parse_timestamp, scale_float_timestamp,
    scale_integer_timestamp,
};

/// Default maximum number of data rows one import accepts (one million).
pub const DEFAULT_MAX_IMPORT_ROWS: usize = 1_000_000;
/// Maximum number of input bytes one import reads (512 MiB).
pub const MAX_IMPORT_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum length of one CSV physical line in bytes (1 MiB).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Maximum number of skipped-row details recorded in [`ImportReport::rows_skipped`].
///
/// The total number of skipped rows is always available in
/// [`ImportReport::rows_skipped_total`]; details beyond this cap are counted but not stored.
pub const MAX_RECORDED_SKIPS: usize = 1000;
/// Number of leading rows sampled to auto-detect the timestamp unit.
pub const UNIT_SAMPLE_ROWS: usize = 16;

/// Input format selection for [`import_reader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportFormat {
    /// Sniff the format from the first non-whitespace byte: `{` or `[` selects JSON, anything
    /// else selects CSV.
    #[default]
    Auto,
    /// Comma/semicolon/tab separated values.
    Csv,
    /// JSON array of rows or object containing an array of rows.
    Json,
}

/// Timestamp unit option for import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimestampUnit {
    /// Detect the unit from the leading rows (seconds, milliseconds, microseconds or ISO-8601).
    #[default]
    Auto,
    /// Integer or decimal Unix epoch seconds.
    Seconds,
    /// Integer or decimal Unix epoch milliseconds.
    Millis,
    /// Integer or decimal Unix epoch microseconds (sub-millisecond digits are truncated).
    Micros,
}

/// Timestamp unit or format that was actually used to decode timestamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedTimestampUnit {
    /// Unix epoch seconds.
    Seconds,
    /// Unix epoch milliseconds.
    Millis,
    /// Unix epoch microseconds.
    Micros,
    /// ISO-8601 date or date-time strings (`YYYY-MM-DD[T ]HH:MM[:SS[.fff]][Z|±HH:MM]`), naive
    /// values treated as UTC.
    Iso8601,
}

/// How duplicate timestamps within one import are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DuplicatePolicy {
    /// Keep the last row read for a timestamp and drop earlier ones.
    #[default]
    KeepLatest,
    /// Keep the first row read for a timestamp and ignore later ones.
    KeepFirst,
    /// Reject every row whose timestamp was already seen; rejected rows are reported as skipped
    /// with [`SkipReason::DuplicateTimestamp`] and counted in
    /// [`ImportReport::duplicates_removed`].
    Reject,
}

/// Explicit mapping from canonical OHLCV fields to source column names.
///
/// Names are matched against header names (CSV) or object keys (JSON) case-insensitively and
/// ignoring spaces, underscores, hyphens, dots, slashes and colons. Explicit mappings require
/// named columns; headerless CSV files use the fixed positional order instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMap {
    /// Source column holding the bar open timestamp.
    pub time: String,
    /// Source column holding the open price.
    pub open: String,
    /// Source column holding the high price.
    pub high: String,
    /// Source column holding the low price.
    pub low: String,
    /// Source column holding the close price.
    pub close: String,
    /// Source column holding the volume.
    pub volume: String,
}

impl ColumnMap {
    /// Creates a column map from the six source column names.
    pub fn new(
        time: impl Into<String>,
        open: impl Into<String>,
        high: impl Into<String>,
        low: impl Into<String>,
        close: impl Into<String>,
        volume: impl Into<String>,
    ) -> Self {
        Self {
            time: time.into(),
            open: open.into(),
            high: high.into(),
            low: low.into(),
            close: close.into(),
            volume: volume.into(),
        }
    }
}

impl Default for ColumnMap {
    fn default() -> Self {
        Self::new("time", "open", "high", "low", "close", "volume")
    }
}

/// Options controlling one import.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportOptions {
    /// Input format; [`ImportFormat::Auto`] sniffs the format in [`import_reader`].
    pub format: ImportFormat,
    /// Optional explicit column mapping; when `None`, common column aliases are auto-detected.
    pub column_map: Option<ColumnMap>,
    /// Timestamp unit or automatic detection.
    pub timestamp_unit: TimestampUnit,
    /// Duplicate timestamp handling.
    pub duplicate_policy: DuplicatePolicy,
    /// Maximum number of data rows to read; exceeding it returns [`ImportError::TooManyRows`].
    pub max_rows: usize,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            format: ImportFormat::Auto,
            column_map: None,
            timestamp_unit: TimestampUnit::Auto,
            duplicate_policy: DuplicatePolicy::KeepLatest,
            max_rows: DEFAULT_MAX_IMPORT_ROWS,
        }
    }
}

impl ImportOptions {
    /// Sets [`ImportOptions::format`].
    pub fn with_format(mut self, format: ImportFormat) -> Self {
        self.format = format;
        self
    }

    /// Sets [`ImportOptions::column_map`].
    pub fn with_column_map(mut self, column_map: ColumnMap) -> Self {
        self.column_map = Some(column_map);
        self
    }

    /// Sets [`ImportOptions::timestamp_unit`].
    pub fn with_timestamp_unit(mut self, timestamp_unit: TimestampUnit) -> Self {
        self.timestamp_unit = timestamp_unit;
        self
    }

    /// Sets [`ImportOptions::duplicate_policy`].
    pub fn with_duplicate_policy(mut self, duplicate_policy: DuplicatePolicy) -> Self {
        self.duplicate_policy = duplicate_policy;
        self
    }

    /// Sets [`ImportOptions::max_rows`].
    pub fn with_max_rows(mut self, max_rows: usize) -> Self {
        self.max_rows = max_rows;
        self
    }
}

/// Why one imported row was skipped.
#[derive(Debug, Clone, PartialEq)]
pub enum SkipReason {
    /// The row did not provide a value for the named canonical field.
    MissingField {
        /// Canonical field name (`time`, `open`, `high`, `low`, `close` or `volume`).
        column: &'static str,
    },
    /// The timestamp could not be parsed, is out of range for the selected unit, or the unit
    /// could not be auto-detected so the timestamp was not decoded.
    InvalidTimestamp,
    /// The named canonical field was not a parseable number.
    InvalidNumber {
        /// Canonical field name (`open`, `high`, `low`, `close` or `volume`).
        column: &'static str,
    },
    /// The parsed values violated the closed-bar invariants (non-finite value, negative volume
    /// or an inconsistent high/low range).
    InvalidBar(BarError),
    /// The timestamp duplicated an earlier row and [`DuplicatePolicy::Reject`] was selected.
    DuplicateTimestamp,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingField { column } => write!(formatter, "missing field '{column}'"),
            Self::InvalidTimestamp => formatter.write_str("invalid timestamp"),
            Self::InvalidNumber { column } => write!(formatter, "invalid number in '{column}'"),
            Self::InvalidBar(error) => write!(formatter, "invalid bar: {error}"),
            Self::DuplicateTimestamp => formatter.write_str("duplicate timestamp"),
        }
    }
}

/// One skipped row and the reason it was skipped.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedRow {
    /// 1-based physical line number for CSV (header and blank lines included) or 1-based row
    /// ordinal for JSON (a recognised header array counts as row 1).
    pub line: u64,
    /// Why the row was skipped.
    pub reason: SkipReason,
}

/// Validation report produced by an import.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    /// Data rows read (excluding a CSV/JSON header row; including skipped rows).
    pub rows_read: usize,
    /// Rows that passed validation and were accepted before duplicate collapsing. For
    /// [`DuplicatePolicy::Reject`] duplicate rows are skipped and not counted here.
    pub rows_accepted: usize,
    /// Details of skipped rows, capped at [`MAX_RECORDED_SKIPS`] entries.
    pub rows_skipped: Vec<SkippedRow>,
    /// Total number of skipped rows (equals `rows_read - rows_accepted`), even when the detail
    /// list is capped.
    pub rows_skipped_total: usize,
    /// Number of rows discarded because their timestamp duplicated an earlier row: for
    /// [DuplicatePolicy::KeepLatest] and [DuplicatePolicy::KeepFirst] the accepted rows collapsed
    /// out of the final bars; for [DuplicatePolicy::Reject] the duplicate rows that were rejected
    /// and skipped.
    pub duplicates_removed: usize,
    /// Timestamp unit/format used for decoding; `None` when auto-detection found no parseable
    /// timestamp among the sampled rows. In that case no row is decoded (every data row is
    /// skipped as [SkipReason::InvalidTimestamp]); set [ImportOptions::timestamp_unit] explicitly
    /// to import the file.
    pub detected_unit: Option<DetectedTimestampUnit>,
    /// Column names in source order (the header row for CSV, the keys of the first object row
    /// for JSON objects, or the canonical positional names for headerless inputs).
    pub headers: Vec<String>,
    /// Whether column names came from the input instead of the canonical positional defaults: a
    /// CSV header row, a JSON header-name array row, or the object keys of the first JSON object
    /// row.
    pub header_detected: bool,
}

/// Bars and validation report produced by a successful import.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportResult {
    /// Accepted closed bars sorted strictly ascending by open time with unique timestamps.
    pub bars: Vec<ClosedBar>,
    /// Counts, skip details, detected unit and headers.
    pub report: ImportReport,
}

/// Error produced by an import that could not complete.
#[derive(Debug)]
pub enum ImportError {
    /// Underlying reader error.
    Io(io::Error),
    /// The input contained no data at all.
    EmptyInput,
    /// Cancellation was requested through the [`CancelFlag`]; no partial result is returned.
    Cancelled,
    /// The input contains more than [`ImportOptions::max_rows`] data rows.
    TooManyRows {
        /// The configured row limit.
        max_rows: usize,
    },
    /// A size limit was exceeded; the string names the limit (for example `"import size"` or
    /// `"CSV line length"`).
    LimitExceeded(&'static str),
    /// Required columns were not found; the list holds the missing column names (canonical
    /// names for auto-detection, mapped names for an explicit [`ColumnMap`]).
    MissingColumns {
        /// Names of the columns that could not be resolved.
        missing: Vec<String>,
    },
    /// A CSV record was malformed at the given physical line.
    Csv {
        /// 1-based physical line number.
        line: u64,
        /// Description of the syntax problem.
        message: String,
    },
    /// The JSON input was not syntactically valid.
    Json(String),
    /// The input structure was unsupported (wrong JSON root, mixed row shapes, or a column
    /// mapping that assigns one column to several fields).
    InvalidStructure(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::EmptyInput => formatter.write_str("import input is empty"),
            Self::Cancelled => formatter.write_str("import was cancelled"),
            Self::TooManyRows { max_rows } => {
                write!(formatter, "import exceeds the limit of {max_rows} rows")
            }
            Self::LimitExceeded(limit) => write!(formatter, "import limit exceeded: {limit}"),
            Self::MissingColumns { missing } => {
                write!(
                    formatter,
                    "missing required columns: {}",
                    missing.join(", ")
                )
            }
            Self::Csv { line, message } => write!(formatter, "CSV error at line {line}: {message}"),
            Self::Json(message) => write!(formatter, "invalid JSON: {message}"),
            Self::InvalidStructure(message) => write!(formatter, "unsupported input: {message}"),
        }
    }
}

impl std::error::Error for ImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Imports OHLCV rows from `reader`, choosing CSV or JSON according to
/// [`ImportOptions::format`].
///
/// # Errors
///
/// Returns an [`ImportError`] for unreadable input, empty input, malformed syntax, missing
/// columns, exceeded limits, cancellation or unsupported structure.
pub fn import_reader(
    reader: impl Read,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
) -> Result<ImportResult, ImportError> {
    let stripped = strip_bom(reader).map_err(ImportError::Io)?;
    let mut buffered = BufReader::new(stripped);
    match options.format {
        ImportFormat::Auto => {
            let sniffed = sniff_format(&mut buffered)?;
            match sniffed.format {
                ImportFormat::Json => {
                    json::import_after_whitespace(buffered, options, cancel, sniffed.skipped_bytes)
                }
                ImportFormat::Csv | ImportFormat::Auto => csv::import_buffered_from(
                    buffered,
                    options,
                    cancel,
                    sniffed.skipped_bytes,
                    sniffed.skipped_newlines,
                ),
            }
        }
        ImportFormat::Json => json::import_buffered(buffered, options, cancel),
        ImportFormat::Csv => csv::import_buffered(buffered, options, cancel),
    }
}

/// Imports OHLCV rows from CSV text in `reader` (ignoring [`ImportOptions::format`]).
///
/// # Errors
///
/// Returns an [`ImportError`] for unreadable input, empty input, malformed CSV, missing columns,
/// exceeded limits or cancellation.
pub fn import_csv(
    reader: impl Read,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
) -> Result<ImportResult, ImportError> {
    let stripped = strip_bom(reader).map_err(ImportError::Io)?;
    csv::import_buffered(BufReader::new(stripped), options, cancel)
}

/// Imports OHLCV rows from JSON text in `reader` (ignoring [`ImportOptions::format`]).
///
/// # Errors
///
/// Returns an [`ImportError`] for unreadable input, empty input, invalid JSON, missing columns,
/// exceeded limits or cancellation.
pub fn import_json(
    reader: impl Read,
    options: &ImportOptions,
    cancel: &dyn CancelFlag,
) -> Result<ImportResult, ImportError> {
    let stripped = strip_bom(reader).map_err(ImportError::Io)?;
    json::import_buffered(BufReader::new(stripped), options, cancel)
}

/// Raw timestamp cell before unit decoding.
pub(crate) enum RawTime<'a> {
    Text(&'a str),
    Integer(i64),
    Unsigned(u64),
    Float(f64),
}

/// Raw price or volume cell before numeric parsing.
pub(crate) enum RawNumber<'a> {
    Text(&'a str),
    Float(f64),
}

impl RawTime<'_> {
    fn into_owned(self) -> String {
        match self {
            Self::Text(text) => text.to_owned(),
            Self::Integer(value) => value.to_string(),
            Self::Unsigned(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
        }
    }
}

impl RawNumber<'_> {
    fn into_owned(self) -> String {
        match self {
            Self::Text(text) => text.to_owned(),
            Self::Float(value) => value.to_string(),
        }
    }
}

/// One data row borrowed from the parser's row buffer.
pub(crate) struct RawRow<'a> {
    pub(crate) line: u64,
    pub(crate) time: RawTime<'a>,
    pub(crate) open: RawNumber<'a>,
    pub(crate) high: RawNumber<'a>,
    pub(crate) low: RawNumber<'a>,
    pub(crate) close: RawNumber<'a>,
    pub(crate) volume: RawNumber<'a>,
}

/// Owned copy of a [RawRow], kept only for the leading rows buffered during unit auto-detection.
struct OwnedRawRow {
    line: u64,
    time: String,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
}

impl OwnedRawRow {
    fn from_row(row: RawRow<'_>) -> Self {
        Self {
            line: row.line,
            time: row.time.into_owned(),
            open: row.open.into_owned(),
            high: row.high.into_owned(),
            low: row.low.into_owned(),
            close: row.close.into_owned(),
            volume: row.volume.into_owned(),
        }
    }

    fn as_row(&self) -> RawRow<'_> {
        RawRow {
            line: self.line,
            time: RawTime::Text(&self.time),
            open: RawNumber::Text(&self.open),
            high: RawNumber::Text(&self.high),
            low: RawNumber::Text(&self.low),
            close: RawNumber::Text(&self.close),
            volume: RawNumber::Text(&self.volume),
        }
    }
}

/// A buffered item awaiting timestamp-unit detection: either a data row or a row that was
/// already classified as skipped before the sink saw it.
enum PendingItem {
    Row(OwnedRawRow),
    Skip { line: u64, reason: SkipReason },
}

/// Shared row validation, unit detection, duplicate handling and report accounting.
pub(crate) struct ImportSink<'a> {
    options: &'a ImportOptions,
    cancel: &'a dyn CancelFlag,
    resolved_unit: Option<DetectedTimestampUnit>,
    detected_unit: Option<DetectedTimestampUnit>,
    detection_done: bool,
    pending: Vec<PendingItem>,
    bars: BTreeMap<Time, ClosedBar>,
    rows_read: usize,
    rows_accepted: usize,
    rows_skipped: Vec<SkippedRow>,
    rows_skipped_total: usize,
    duplicates_removed: usize,
    headers: Vec<String>,
    header_detected: bool,
}

impl<'a> ImportSink<'a> {
    pub(crate) fn new(options: &'a ImportOptions, cancel: &'a dyn CancelFlag) -> Self {
        let (resolved_unit, detected_unit, detection_done) = match options.timestamp_unit {
            TimestampUnit::Auto => (None, None, false),
            TimestampUnit::Seconds => (
                Some(DetectedTimestampUnit::Seconds),
                Some(DetectedTimestampUnit::Seconds),
                true,
            ),
            TimestampUnit::Millis => (
                Some(DetectedTimestampUnit::Millis),
                Some(DetectedTimestampUnit::Millis),
                true,
            ),
            TimestampUnit::Micros => (
                Some(DetectedTimestampUnit::Micros),
                Some(DetectedTimestampUnit::Micros),
                true,
            ),
        };
        Self {
            options,
            cancel,
            resolved_unit,
            detected_unit,
            detection_done,
            pending: Vec::new(),
            bars: BTreeMap::new(),
            rows_read: 0,
            rows_accepted: 0,
            rows_skipped: Vec::new(),
            rows_skipped_total: 0,
            duplicates_removed: 0,
            headers: Vec::new(),
            header_detected: false,
        }
    }

    pub(crate) fn set_headers(&mut self, headers: Vec<String>, detected: bool) {
        self.headers = headers;
        self.header_detected = detected;
    }

    /// Checks cancellation and the row limit, then counts one data row as read.
    pub(crate) fn begin_row(&mut self) -> Result<(), ImportError> {
        if self.cancel.is_cancelled() {
            return Err(ImportError::Cancelled);
        }
        if self.rows_read >= self.options.max_rows {
            return Err(ImportError::TooManyRows {
                max_rows: self.options.max_rows,
            });
        }
        self.rows_read += 1;
        Ok(())
    }

    pub(crate) fn skip(&mut self, line: u64, reason: SkipReason) {
        self.rows_skipped_total += 1;
        if self.rows_skipped.len() < MAX_RECORDED_SKIPS {
            self.rows_skipped.push(SkippedRow { line, reason });
        }
    }

    pub(crate) fn push_raw(&mut self, row: RawRow<'_>) -> Result<(), ImportError> {
        if !self.detection_done {
            return self.push_item(PendingItem::Row(OwnedRawRow::from_row(row)));
        }
        self.process_row(row);
        Ok(())
    }

    /// Records a skipped row while preserving chronological report order with buffered rows.
    pub(crate) fn push_skip(&mut self, line: u64, reason: SkipReason) -> Result<(), ImportError> {
        if !self.detection_done {
            return self.push_item(PendingItem::Skip { line, reason });
        }
        self.skip(line, reason);
        Ok(())
    }

    fn push_item(&mut self, item: PendingItem) -> Result<(), ImportError> {
        self.pending.push(item);
        if self.pending.len() >= UNIT_SAMPLE_ROWS {
            self.finish_detection();
            self.flush_pending()?;
        }
        Ok(())
    }

    fn apply_item(&mut self, item: PendingItem) {
        match item {
            PendingItem::Row(row) => {
                let raw = row.as_row();
                self.process_row(raw);
            }
            PendingItem::Skip { line, reason } => self.skip(line, reason),
        }
    }

    /// Resolves the timestamp unit once from the buffered leading rows.
    ///
    /// When auto-detection finds no parseable timestamp, the unit stays unresolved: rows are
    /// never decoded with a guessed unit (which would silently mis-scale milliseconds or
    /// microseconds as seconds) and are skipped as `InvalidTimestamp` instead.
    fn finish_detection(&mut self) {
        if self.detection_done {
            return;
        }
        let detected = detect_timestamp_unit(self.pending.iter().filter_map(|item| match item {
            PendingItem::Row(row) => Some(row.time.as_str()),
            PendingItem::Skip { .. } => None,
        }));
        self.detected_unit = detected;
        self.resolved_unit = detected;
        self.detection_done = true;
    }

    fn flush_pending(&mut self) -> Result<(), ImportError> {
        if self.cancel.is_cancelled() {
            return Err(ImportError::Cancelled);
        }
        for item in std::mem::take(&mut self.pending) {
            self.apply_item(item);
        }
        Ok(())
    }

    fn process_row(&mut self, raw: RawRow<'_>) {
        // Without a resolved unit (auto-detection found no parseable sample) no timestamp can be
        // decoded; skip the row instead of guessing a unit that could mis-scale it.
        let Some(unit) = self.resolved_unit else {
            self.skip(raw.line, SkipReason::InvalidTimestamp);
            return;
        };
        let Some(time) = decode_time(raw.time, unit) else {
            self.skip(raw.line, SkipReason::InvalidTimestamp);
            return;
        };
        let open = match decode_number(raw.open) {
            Ok(value) => value,
            Err(()) => {
                self.skip(raw.line, SkipReason::InvalidNumber { column: "open" });
                return;
            }
        };
        let high = match decode_number(raw.high) {
            Ok(value) => value,
            Err(()) => {
                self.skip(raw.line, SkipReason::InvalidNumber { column: "high" });
                return;
            }
        };
        let low = match decode_number(raw.low) {
            Ok(value) => value,
            Err(()) => {
                self.skip(raw.line, SkipReason::InvalidNumber { column: "low" });
                return;
            }
        };
        let close = match decode_number(raw.close) {
            Ok(value) => value,
            Err(()) => {
                self.skip(raw.line, SkipReason::InvalidNumber { column: "close" });
                return;
            }
        };
        let volume = match decode_number(raw.volume) {
            Ok(value) => value,
            Err(()) => {
                self.skip(raw.line, SkipReason::InvalidNumber { column: "volume" });
                return;
            }
        };
        let bar = match ClosedBar::new(time, open, high, low, close, volume) {
            Ok(bar) => bar,
            Err(error) => {
                self.skip(raw.line, SkipReason::InvalidBar(error));
                return;
            }
        };
        if let std::collections::btree_map::Entry::Vacant(slot) = self.bars.entry(time) {
            slot.insert(bar);
            self.rows_accepted += 1;
            return;
        }
        match self.options.duplicate_policy {
            DuplicatePolicy::KeepLatest => {
                self.bars.insert(time, bar);
                self.rows_accepted += 1;
                self.duplicates_removed += 1;
            }
            DuplicatePolicy::KeepFirst => {
                self.rows_accepted += 1;
                self.duplicates_removed += 1;
            }
            DuplicatePolicy::Reject => {
                self.duplicates_removed += 1;
                self.skip(raw.line, SkipReason::DuplicateTimestamp);
            }
        }
    }

    pub(crate) fn finish(mut self) -> Result<ImportResult, ImportError> {
        self.finish_detection();
        self.flush_pending()?;
        let bars: Vec<ClosedBar> = self.bars.into_values().collect();
        Ok(ImportResult {
            bars,
            report: ImportReport {
                rows_read: self.rows_read,
                rows_accepted: self.rows_accepted,
                rows_skipped: self.rows_skipped,
                rows_skipped_total: self.rows_skipped_total,
                duplicates_removed: self.duplicates_removed,
                detected_unit: self.detected_unit,
                headers: self.headers,
                header_detected: self.header_detected,
            },
        })
    }
}

fn decode_time(raw: RawTime<'_>, unit: DetectedTimestampUnit) -> Option<i64> {
    match raw {
        RawTime::Text(text) => parse_timestamp(text, unit),
        RawTime::Integer(value) => scale_integer_timestamp(value, unit),
        RawTime::Unsigned(value) => i64::try_from(value)
            .ok()
            .and_then(|value| scale_integer_timestamp(value, unit)),
        RawTime::Float(value) => scale_float_timestamp(value, unit),
    }
}

fn decode_number(raw: RawNumber<'_>) -> Result<f64, ()> {
    match raw {
        RawNumber::Text(text) => parse_number(text),
        RawNumber::Float(value) => Ok(value),
    }
}

/// Reader that yields an optional byte prefix before delegating to the inner reader.
struct PrefixReader<R> {
    prefix: Vec<u8>,
    offset: usize,
    inner: R,
}

impl<R: Read> Read for PrefixReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.offset < self.prefix.len() {
            let Some(source) = self.prefix.get(self.offset..) else {
                return Ok(0);
            };
            let count = source.len().min(buffer.len());
            let (Some(target), Some(bytes)) = (buffer.get_mut(..count), source.get(..count)) else {
                return Ok(0);
            };
            target.copy_from_slice(bytes);
            self.offset += count;
            return Ok(count);
        }
        self.inner.read(buffer)
    }
}

/// Reads up to three leading bytes and removes a UTF-8 byte order mark when present.
fn strip_bom<R: Read>(mut reader: R) -> io::Result<PrefixReader<R>> {
    const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
    let mut prefix = [0u8; 3];
    let mut filled = 0usize;
    while filled < prefix.len() {
        let Some(target) = prefix.get_mut(filled..) else {
            break;
        };
        match reader.read(target) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    let bytes = prefix.get(..filled).unwrap_or(&[]).to_vec();
    let prefix = if bytes.as_slice() == BOM {
        Vec::new()
    } else {
        bytes
    };
    Ok(PrefixReader {
        prefix,
        offset: 0,
        inner: reader,
    })
}

/// Outcome of peeking at the first non-whitespace byte of an import input.
struct Sniffed {
    format: ImportFormat,
    /// Leading whitespace bytes consumed while sniffing; counted toward [MAX_IMPORT_BYTES].
    skipped_bytes: u64,
    /// Leading newline bytes consumed while sniffing; keeps CSV line numbers physical.
    skipped_newlines: u64,
}

/// Peeks at the first non-whitespace byte to choose between JSON and CSV.
///
/// Only the leading whitespace before that byte is consumed. The consumed byte and newline counts
/// are handed to the parser so CSV physical line numbers and the import byte budget stay exact
/// without buffering the whitespace, however many reader fills it spans.
fn sniff_format<R: BufRead>(reader: &mut R) -> Result<Sniffed, ImportError> {
    let mut skipped_bytes = 0u64;
    let mut skipped_newlines = 0u64;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return if skipped_bytes > MAX_IMPORT_BYTES {
                Err(ImportError::LimitExceeded("import size"))
            } else {
                Err(ImportError::EmptyInput)
            };
        }
        let whitespace = available
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .unwrap_or(available.len());
        let chunk = available.get(..whitespace).unwrap_or(&[]);
        skipped_bytes = skipped_bytes.saturating_add(chunk.len() as u64);
        skipped_newlines = skipped_newlines
            .saturating_add(chunk.iter().filter(|&&byte| byte == b'\n').count() as u64);
        if skipped_bytes > MAX_IMPORT_BYTES {
            return Err(ImportError::LimitExceeded("import size"));
        }
        let first_byte = available.get(whitespace).copied();
        reader.consume(whitespace);
        if let Some(byte) = first_byte {
            let format = match byte {
                b'{' | b'[' => ImportFormat::Json,
                _ => ImportFormat::Csv,
            };
            return Ok(Sniffed {
                format,
                skipped_bytes,
                skipped_newlines,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Instant;

    use ochart_core::BarError;

    use super::*;
    use crate::cancel::CancelToken;

    fn csv(text: &str, options: &ImportOptions) -> Result<ImportResult, ImportError> {
        import_csv(text.as_bytes(), options, &|| false)
    }

    fn json(text: &str, options: &ImportOptions) -> Result<ImportResult, ImportError> {
        import_json(text.as_bytes(), options, &|| false)
    }

    fn reader(text: &str, options: &ImportOptions) -> Result<ImportResult, ImportError> {
        import_reader(text.as_bytes(), options, &|| false)
    }

    fn options() -> ImportOptions {
        ImportOptions::default()
    }

    const HEADER: &str = "time,open,high,low,close,volume\n";

    #[test]
    fn csv_with_header_imports_bars_and_reports() {
        let text = format!(
            "{HEADER}1700000000,10,12,9,11,100\n1700000060,11,13,10,12,200\n1700000120,12,14,11,13,300\n"
        );
        let result = csv(&text, &options()).expect("import");
        assert_eq!(result.bars.len(), 3);
        assert_eq!(result.bars[0].time(), 1_700_000_000_000);
        assert_eq!(result.bars[0].open(), 10.0);
        assert_eq!(result.bars[0].high(), 12.0);
        assert_eq!(result.bars[0].low(), 9.0);
        assert_eq!(result.bars[0].close(), 11.0);
        assert_eq!(result.bars[0].volume(), 100.0);
        assert_eq!(result.bars[2].time(), 1_700_000_120_000);
        let report = result.report;
        assert_eq!(report.rows_read, 3);
        assert_eq!(report.rows_accepted, 3);
        assert_eq!(report.rows_skipped_total, 0);
        assert!(report.rows_skipped.is_empty());
        assert_eq!(report.duplicates_removed, 0);
        assert_eq!(report.detected_unit, Some(DetectedTimestampUnit::Seconds));
        assert_eq!(
            report.headers,
            vec!["time", "open", "high", "low", "close", "volume"]
        );
        assert!(report.header_detected);
    }

    #[test]
    fn csv_headerless_uses_positional_columns() {
        let text = "1700000000,10,12,9,11,100\n1700000060,11,13,10,12,200\n";
        let result = csv(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert!(!result.report.header_detected);
        assert_eq!(
            result.report.headers,
            vec!["time", "open", "high", "low", "close", "volume"]
        );
        assert_eq!(result.bars[1].time(), 1_700_000_060_000);
    }

    #[test]
    fn csv_quoted_fields_crlf_and_blank_lines_keep_physical_line_numbers() {
        let text = "time,open,high,low,close,volume\r\n\r\n\"1700000000\",\"10\",\"12\",\"9\",\"11\",\"100\"\r\n1700000060,11,13,10,12,200\r\n\r\nnot-a-time,11,13,10,12,200\r\n1700000180,13,15,12,14,400";
        let result = csv(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 3);
        assert_eq!(result.bars[0].time(), 1_700_000_000_000);
        assert_eq!(result.report.rows_read, 4);
        assert_eq!(result.report.rows_skipped_total, 1);
        assert_eq!(result.report.rows_skipped.len(), 1);
        assert_eq!(result.report.rows_skipped[0].line, 6);
        assert_eq!(
            result.report.rows_skipped[0].reason,
            SkipReason::InvalidTimestamp
        );
    }

    #[test]
    fn csv_aliases_extra_columns_and_iso_timestamps() {
        let text = "Symbol,Date,Open,High,Low,Close,Vol\nBTCUSD,2026-01-01,10,12,9,11,100\nBTCUSD,2026-01-01T00:05:00Z,11,13,10,12,200\n";
        let result = csv(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.bars[0].time(), 1_767_225_600_000);
        assert_eq!(result.bars[1].time(), 1_767_225_900_000);
        assert_eq!(
            result.report.detected_unit,
            Some(DetectedTimestampUnit::Iso8601)
        );
        assert_eq!(result.report.headers[0], "Symbol");
        assert!(result.report.header_detected);
    }

    #[test]
    fn csv_semicolon_and_tab_delimiters_are_detected() {
        let semicolon = "time;open;high;low;close;volume\n1700000000;10;12;9;11;100\n";
        assert_eq!(csv(semicolon, &options()).expect("import").bars.len(), 1);
        let tab = "time\topen\thigh\tlow\tclose\tvolume\n1700000000\t10\t12\t9\t11\t100\n";
        assert_eq!(csv(tab, &options()).expect("import").bars.len(), 1);
    }

    #[test]
    fn csv_explicit_column_map_overrides_aliases() {
        let text = "when,bid,top,bottom,last,size\n1700000000,10,12,9,11,100\n";
        let map = ColumnMap::new("when", "bid", "top", "bottom", "last", "size");
        let result = csv(text, &options().with_column_map(map)).expect("import");
        assert_eq!(result.bars.len(), 1);
        assert_eq!(result.bars[0].close(), 11.0);

        let wrong = ColumnMap::new("when", "bid", "top", "bottom", "last", "missing");
        let error = csv(text, &options().with_column_map(wrong)).expect_err("missing column");
        match error {
            ImportError::MissingColumns { missing } => assert_eq!(missing, vec!["missing"]),
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn csv_timestamp_unit_override_wins_over_auto_detection() {
        // Auto would treat 1_700_000_000_000 as milliseconds.
        let text = "time,open,high,low,close,volume\n1700000000000,10,12,9,11,100\n";
        let auto = csv(text, &options()).expect("auto");
        assert_eq!(auto.bars[0].time(), 1_700_000_000_000);
        assert_eq!(
            auto.report.detected_unit,
            Some(DetectedTimestampUnit::Millis)
        );

        let as_seconds =
            csv(text, &options().with_timestamp_unit(TimestampUnit::Seconds)).expect("override");
        assert_eq!(as_seconds.bars[0].time(), 1_700_000_000_000_000);
        assert_eq!(
            as_seconds.report.detected_unit,
            Some(DetectedTimestampUnit::Seconds)
        );

        let small = "time,open,high,low,close,volume\n1700000000,10,12,9,11,100\n";
        let as_millis =
            csv(small, &options().with_timestamp_unit(TimestampUnit::Millis)).expect("override");
        assert_eq!(as_millis.bars[0].time(), 1_700_000_000);
        assert_eq!(
            as_millis.report.detected_unit,
            Some(DetectedTimestampUnit::Millis)
        );
    }

    #[test]
    fn csv_auto_detects_millis_and_micros() {
        let millis = "time,open,high,low,close,volume\n1700000000123,10,12,9,11,100\n1700000060123,10,12,9,11,100\n";
        let result = csv(millis, &options()).expect("import");
        assert_eq!(
            result.report.detected_unit,
            Some(DetectedTimestampUnit::Millis)
        );
        assert_eq!(result.bars[0].time(), 1_700_000_000_123);
        assert_eq!(result.bars[1].time(), 1_700_000_060_123);

        let micros = "time,open,high,low,close,volume\n1700000000123456,10,12,9,11,100\n1700000060123456,10,12,9,11,100\n";
        let result = csv(micros, &options()).expect("import");
        assert_eq!(
            result.report.detected_unit,
            Some(DetectedTimestampUnit::Micros)
        );
        assert_eq!(result.bars[0].time(), 1_700_000_000_123);
        assert_eq!(result.bars[1].time(), 1_700_000_060_123);
    }

    #[test]
    fn failed_timestamp_auto_detection_never_guesses_seconds() {
        // The first 16 data rows carry unparseable timestamps, then valid millisecond timestamps
        // arrive. Auto-detection must not fall back to seconds and turn 1700000000123 into
        // 1700000000123000: the unit stays unknown and every row is skipped as InvalidTimestamp.
        let mut text = String::from(HEADER);
        for _ in 0..UNIT_SAMPLE_ROWS {
            text.push_str("bad,10,12,9,11,100\n");
        }
        text.push_str("1700000000123,10,12,9,11,100\n");
        text.push_str("1700000060123,10,12,9,11,100\n");
        let result = csv(&text, &options()).expect("import completes with skipped rows");
        assert!(result.bars.is_empty());
        assert_eq!(result.report.detected_unit, None);
        assert_eq!(result.report.rows_read, UNIT_SAMPLE_ROWS + 2);
        assert_eq!(result.report.rows_accepted, 0);
        assert_eq!(result.report.rows_skipped_total, UNIT_SAMPLE_ROWS + 2);
        assert!(
            result
                .report
                .rows_skipped
                .iter()
                .all(|row| row.reason == SkipReason::InvalidTimestamp)
        );
        assert!(
            result
                .bars
                .iter()
                .all(|bar| bar.time() != 1_700_000_000_123_000)
        );

        // An explicit unit override decodes the same file.
        let explicit =
            csv(&text, &options().with_timestamp_unit(TimestampUnit::Millis)).expect("import");
        assert_eq!(explicit.bars.len(), 2);
        assert_eq!(explicit.bars[0].time(), 1_700_000_000_123);
        assert_eq!(explicit.bars[1].time(), 1_700_000_060_123);
        assert_eq!(
            explicit.report.detected_unit,
            Some(DetectedTimestampUnit::Millis)
        );
        assert_eq!(explicit.report.rows_skipped_total, UNIT_SAMPLE_ROWS);

        // The same rule applies to JSON rows after the sample window.
        let mut json_text = String::from("[");
        for index in 0..UNIT_SAMPLE_ROWS {
            if index > 0 {
                json_text.push(',');
            }
            json_text
                .push_str(r#"{"time":"bad","open":10,"high":12,"low":9,"close":11,"volume":100}"#);
        }
        json_text.push_str(
            r#",{"time":1700000000123,"open":10,"high":12,"low":9,"close":11,"volume":100}]"#,
        );
        let result = json(&json_text, &options()).expect("import");
        assert!(result.bars.is_empty());
        assert_eq!(result.report.detected_unit, None);
        assert_eq!(result.report.rows_skipped_total, UNIT_SAMPLE_ROWS + 1);
        assert_eq!(
            result
                .report
                .rows_skipped
                .last()
                .map(|row| row.reason.clone()),
            Some(SkipReason::InvalidTimestamp)
        );
    }

    #[test]
    fn csv_invalid_rows_are_skipped_with_reasons() {
        let text = "time,open,high,low,close,volume\noops,10,12,9,11,100\n1700000000,abc,12,9,11,100\n1700000060,10,8,9,11,100\n1700000120,10,12,9,11,-5\n1700000180,10,NaN,9,11,100\n1700000240,10,12\n1700000300,10,12,9,11,100\n";
        let result = csv(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 1);
        assert_eq!(result.bars[0].time(), 1_700_000_300_000);
        let report = result.report;
        assert_eq!(report.rows_read, 7);
        assert_eq!(report.rows_accepted, 1);
        assert_eq!(report.rows_skipped_total, 6);
        let reasons: Vec<(u64, SkipReason)> = report
            .rows_skipped
            .iter()
            .map(|row| (row.line, row.reason.clone()))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (2, SkipReason::InvalidTimestamp),
                (3, SkipReason::InvalidNumber { column: "open" }),
                (4, SkipReason::InvalidBar(BarError::InconsistentRange)),
                (5, SkipReason::InvalidBar(BarError::NegativeVolume)),
                (6, SkipReason::InvalidBar(BarError::NonFinite("high"))),
                (7, SkipReason::MissingField { column: "low" }),
            ]
        );
    }

    #[test]
    fn duplicate_policies_behave_as_documented() {
        let text = "time,open,high,low,close,volume\n1700000000,10,12,9,11,100\n1700000060,10,12,9,11,200\n1700000000,20,22,19,21,300\n";

        let latest = csv(
            text,
            &options().with_duplicate_policy(DuplicatePolicy::KeepLatest),
        )
        .expect("import");
        assert_eq!(latest.bars.len(), 2);
        assert_eq!(latest.bars[0].close(), 21.0);
        assert_eq!(latest.report.rows_read, 3);
        assert_eq!(latest.report.rows_accepted, 3);
        assert_eq!(latest.report.duplicates_removed, 1);
        assert_eq!(latest.report.rows_skipped_total, 0);

        let first = csv(
            text,
            &options().with_duplicate_policy(DuplicatePolicy::KeepFirst),
        )
        .expect("import");
        assert_eq!(first.bars.len(), 2);
        assert_eq!(first.bars[0].close(), 11.0);
        assert_eq!(first.report.rows_read, 3);
        assert_eq!(first.report.rows_accepted, 3);
        assert_eq!(first.report.duplicates_removed, 1);
        assert_eq!(first.report.rows_skipped_total, 0);

        let reject = csv(
            text,
            &options().with_duplicate_policy(DuplicatePolicy::Reject),
        )
        .expect("import");
        assert_eq!(reject.bars.len(), 2);
        assert_eq!(reject.bars[0].close(), 11.0);
        assert_eq!(reject.report.rows_read, 3);
        assert_eq!(reject.report.rows_accepted, 2);
        assert_eq!(reject.report.duplicates_removed, 1);
        assert_eq!(reject.report.rows_skipped_total, 1);
        assert_eq!(reject.report.rows_skipped[0].line, 4);
        assert_eq!(
            reject.report.rows_skipped[0].reason,
            SkipReason::DuplicateTimestamp
        );
    }

    #[test]
    fn output_is_sorted_ascending_regardless_of_input_order() {
        let text = "time,open,high,low,close,volume\n1700000120,10,12,9,11,100\n1700000000,10,12,9,11,100\n1700000060,10,12,9,11,100\n";
        let result = csv(text, &options()).expect("import");
        let times: Vec<i64> = result.bars.iter().map(ClosedBar::time).collect();
        assert_eq!(
            times,
            vec![1_700_000_000_000, 1_700_000_060_000, 1_700_000_120_000]
        );
    }

    #[test]
    fn max_rows_limit_is_enforced() {
        let text = format!(
            "{HEADER}1700000000,10,12,9,11,100\n1700000060,10,12,9,11,100\n1700000120,10,12,9,11,100\n"
        );
        let error = csv(&text, &options().with_max_rows(2)).expect_err("too many rows");
        assert!(matches!(error, ImportError::TooManyRows { max_rows: 2 }));
        let ok = csv(&text, &options().with_max_rows(3)).expect("exact limit");
        assert_eq!(ok.bars.len(), 3);
        let empty = csv(HEADER, &options().with_max_rows(0)).expect("header only");
        assert!(empty.bars.is_empty());
        let error = csv(&text, &options().with_max_rows(0)).expect_err("zero limit");
        assert!(matches!(error, ImportError::TooManyRows { max_rows: 0 }));
    }

    #[test]
    fn cancellation_stops_import_mid_stream() {
        let text = format!(
            "{HEADER}1700000000,10,12,9,11,100\n1700000060,10,12,9,11,100\n1700000120,10,12,9,11,100\n1700000180,10,12,9,11,100\n1700000240,10,12,9,11,100\n"
        );
        let token = CancelToken::new();
        token.cancel();
        assert!(matches!(
            import_csv(text.as_bytes(), &options(), &token),
            Err(ImportError::Cancelled)
        ));

        let calls = Cell::new(0usize);
        let flag = || {
            let count = calls.get();
            calls.set(count + 1);
            count >= 3
        };
        let error = import_csv(text.as_bytes(), &options(), &flag).expect_err("cancelled");
        assert!(matches!(error, ImportError::Cancelled));

        // Cancelling after all rows were consumed still reports cancellation at finish.
        let calls = Cell::new(0usize);
        let short = format!("{HEADER}1700000000,10,12,9,11,100\n");
        let flag = || {
            let count = calls.get();
            calls.set(count + 1);
            count >= 1
        };
        assert!(matches!(
            import_csv(short.as_bytes(), &options(), &flag),
            Err(ImportError::Cancelled)
        ));
    }

    #[test]
    fn empty_and_blank_inputs_report_empty_input() {
        assert!(matches!(csv("", &options()), Err(ImportError::EmptyInput)));
        assert!(matches!(
            csv("  \n\r\n\t\n", &options()),
            Err(ImportError::EmptyInput)
        ));
        assert!(matches!(json("", &options()), Err(ImportError::EmptyInput)));
        assert!(matches!(
            json("  \n\t ", &options()),
            Err(ImportError::EmptyInput)
        ));
        assert!(matches!(
            reader("   ", &options()),
            Err(ImportError::EmptyInput)
        ));
    }

    #[test]
    fn csv_header_only_and_empty_json_array_are_valid_empty_results() {
        let header_only = csv(HEADER, &options()).expect("header only");
        assert!(header_only.bars.is_empty());
        assert_eq!(header_only.report.rows_read, 0);
        assert!(header_only.report.header_detected);
        let empty_json = json("[]", &options()).expect("empty array");
        assert!(empty_json.bars.is_empty());
        assert_eq!(empty_json.report.rows_read, 0);
        assert_eq!(empty_json.report.detected_unit, None);
    }

    #[test]
    fn csv_syntax_errors_report_the_physical_line() {
        let unterminated =
            format!("{HEADER}1700000000,10,12,9,11,100\n\"1700000060,10,12,9,11,100\n");
        match csv(&unterminated, &options()) {
            Err(ImportError::Csv { line, message }) => {
                assert_eq!(line, 3);
                assert!(message.contains("unterminated"));
            }
            other => panic!("unexpected result {other:?}"),
        }
        let trailing = format!("{HEADER}\"closed\"x,10,12,9,11,100\n");
        match csv(&trailing, &options()) {
            Err(ImportError::Csv { line, .. }) => assert_eq!(line, 2),
            other => panic!("unexpected result {other:?}"),
        }
    }

    #[test]
    fn csv_invalid_utf8_is_rejected() {
        let mut bytes = HEADER.as_bytes().to_vec();
        bytes.extend_from_slice(b"1700000000,10,12,9,11,\xff\n");
        match import_csv(bytes.as_slice(), &options(), &|| false) {
            Err(ImportError::Csv { line, message }) => {
                assert_eq!(line, 2);
                assert!(message.contains("UTF-8"));
            }
            other => panic!("unexpected result {other:?}"),
        }
    }

    #[test]
    fn utf8_bom_is_stripped_for_csv_and_json() {
        let mut csv_bytes = vec![0xEF, 0xBB, 0xBF];
        csv_bytes.extend_from_slice(format!("{HEADER}1700000000,10,12,9,11,100\n").as_bytes());
        let result = import_csv(csv_bytes.as_slice(), &options(), &|| false).expect("csv");
        assert_eq!(result.report.headers[0], "time");
        assert_eq!(result.bars.len(), 1);

        let mut json_bytes = vec![0xEF, 0xBB, 0xBF];
        json_bytes.extend_from_slice(
            br#"[{"time":1700000000,"open":10,"high":12,"low":9,"close":11,"volume":100}]"#,
        );
        let result = import_json(json_bytes.as_slice(), &options(), &|| false).expect("json");
        assert_eq!(result.bars.len(), 1);
        // Auto-format sniffing also works after a BOM.
        let result = import_reader(json_bytes.as_slice(), &options(), &|| false).expect("auto");
        assert_eq!(result.bars.len(), 1);
    }

    #[test]
    fn overlong_csv_lines_are_rejected() {
        let mut text = String::from(HEADER);
        text.push_str(&"a".repeat(MAX_LINE_BYTES + 1));
        text.push('\n');
        assert!(matches!(
            csv(&text, &options()),
            Err(ImportError::LimitExceeded("CSV line length"))
        ));
    }

    #[test]
    fn skipped_row_details_are_capped_but_total_is_exact() {
        let mut text = String::from(HEADER);
        for _ in 0..(MAX_RECORDED_SKIPS + 5) {
            text.push_str("bad,10,12,9,11,100\n");
        }
        let result = csv(&text, &options()).expect("import");
        assert!(result.bars.is_empty());
        assert_eq!(result.report.rows_read, MAX_RECORDED_SKIPS + 5);
        assert_eq!(result.report.rows_accepted, 0);
        assert_eq!(result.report.rows_skipped_total, MAX_RECORDED_SKIPS + 5);
        assert_eq!(result.report.rows_skipped.len(), MAX_RECORDED_SKIPS);
    }

    #[test]
    fn json_array_of_objects_imports() {
        let text = r#"[
            {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000060, "open": 11, "high": 13, "low": 10, "close": 12, "volume": 200.5}
        ]"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.bars[0].time(), 1_700_000_000_000);
        assert_eq!(result.bars[1].volume(), 200.5);
        let report = result.report;
        assert_eq!(report.rows_read, 2);
        assert_eq!(report.detected_unit, Some(DetectedTimestampUnit::Seconds));
        assert!(report.header_detected);
        assert_eq!(
            report.headers,
            vec!["close", "high", "low", "open", "time", "volume"]
        );
    }

    #[test]
    fn json_object_wrapper_streams_the_first_array_field() {
        let text = r#"{
            "symbol": "BTCUSD",
            "meta": {"exchange": "demo", "tags": ["a", "b"]},
            "bars": [
                {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
                {"time": 1700000060, "open": 11, "high": 13, "low": 10, "close": 12, "volume": 200}
            ],
            "extra": [1, 2, 3, {"ignored": true}]
        }"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.report.rows_read, 2);
    }

    #[test]
    fn json_object_wrapper_selects_rows_by_key_regardless_of_order() {
        // Metadata arrays before the rows array must not be mistaken for rows.
        let text = r#"{
            "symbol": "BTCUSD",
            "tags": ["crypto", "demo"],
            "columns": ["time", "open", "high", "low", "close", "volume"],
            "bars": [
                {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
                {"time": 1700000060, "open": 11, "high": 13, "low": 10, "close": 12, "volume": 200}
            ]
        }"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.report.rows_read, 2);

        // Arrays of objects under non-rows keys are ignored even when they come first in the
        // document or sort before the rows key, so the selection is order-independent.
        let text = r#"{
            "warnings": [{"code": 1}],
            "alerts": [{"symbol": "X", "level": 10}],
            "bars": [
                {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}
            ]
        }"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 1);
        assert_eq!(result.report.rows_read, 1);

        let text = r#"{
            "alerts": [{"code": 1}, {"code": 2}],
            "data": [
                {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
                {"time": 1700000060, "open": 11, "high": 13, "low": 10, "close": 12, "volume": 200}
            ]
        }"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);

        // A non-conventional key is not treated as rows; the error explains the expected keys.
        let text = r#"{"payload": [{"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}]}"#;
        match json(text, &options()) {
            Err(ImportError::InvalidStructure(message)) => {
                assert!(message.contains("bars"));
            }
            other => panic!("unexpected result {other:?}"),
        }
        let text = r#"{"numbers": [1, 2, 3], "tags": ["a", "b"]}"#;
        assert!(matches!(
            json(text, &options()),
            Err(ImportError::InvalidStructure(_))
        ));
    }

    #[test]
    fn json_array_rows_support_optional_header_and_positional_order() {
        let with_header = r#"[["time","open","high","low","close","volume"],
            [1700000000, 10, 12, 9, 11, 100],
            [1700000060, 11, 13, 10, 12, 200]]"#;
        let result = json(with_header, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert!(result.report.header_detected);
        assert_eq!(result.report.rows_read, 2);
        assert_eq!(result.report.headers[0], "time");

        let headerless = r#"[[1700000000, 10, 12, 9, 11, 100], [1700000060, 11, 13, 10, 12, 200]]"#;
        let result = json(headerless, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert!(!result.report.header_detected);
        assert_eq!(
            result.report.headers,
            vec!["time", "open", "high", "low", "close", "volume"]
        );

        // All-string numeric rows are data, not a header.
        let string_rows = r#"[["1700000000","10","12","9","11","100"]]"#;
        let result = json(string_rows, &options()).expect("import");
        assert_eq!(result.bars.len(), 1);
        assert!(!result.report.header_detected);

        // Reordered columns in a JSON header row are honoured.
        let reordered = r#"[["close","time","open","high","low","volume"],
            [11, 1700000000, 10, 12, 9, 100]]"#;
        let result = json(reordered, &options()).expect("import");
        assert_eq!(result.bars[0].close(), 11.0);
        assert_eq!(result.bars[0].time(), 1_700_000_000_000);
    }

    #[test]
    fn json_string_values_and_iso_timestamps_import() {
        let text = r#"[
            {"date": "2026-01-01T00:00:00Z", "o": "10.5", "h": "12", "l": "9", "c": "11", "v": "100"},
            {"date": "2026-01-01 00:05:00", "o": 11, "h": 13, "l": 10, "c": 12, "v": 200}
        ]"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.bars[0].time(), 1_767_225_600_000);
        assert_eq!(result.bars[1].time(), 1_767_225_900_000);
        assert_eq!(
            result.report.detected_unit,
            Some(DetectedTimestampUnit::Iso8601)
        );
        assert_eq!(result.bars[0].open(), 10.5);
    }

    #[test]
    fn json_invalid_rows_are_skipped_and_missing_keys_reported() {
        let text = r#"[
            {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": "oops", "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000120, "open": "abc", "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000180, "open": 10, "high": "NaN", "low": 9, "close": 11, "volume": 100},
            {"time": 1700000240, "open": 10, "high": 12, "low": 9, "close": 11},
            {"time": 1700000300, "open": 10, "high": 12, "low": 9, "close": 11, "volume": null},
            {"time": 1700000360, "open": 10, "high": 8, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000420, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}
        ]"#;
        let result = json(text, &options()).expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.report.rows_read, 8);
        assert_eq!(result.report.rows_accepted, 2);
        assert_eq!(result.report.rows_skipped_total, 6);
        let reasons: Vec<(u64, SkipReason)> = result
            .report
            .rows_skipped
            .iter()
            .map(|row| (row.line, row.reason.clone()))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (2, SkipReason::InvalidTimestamp),
                (3, SkipReason::InvalidNumber { column: "open" }),
                (4, SkipReason::InvalidBar(BarError::NonFinite("high"))),
                (5, SkipReason::MissingField { column: "volume" }),
                (6, SkipReason::InvalidNumber { column: "volume" }),
                (7, SkipReason::InvalidBar(BarError::InconsistentRange)),
            ]
        );
    }

    #[test]
    fn json_duplicate_policy_is_applied() {
        let text = r#"[
            {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000060, "open": 10, "high": 12, "low": 9, "close": 12, "volume": 100},
            {"time": 1700000000, "open": 20, "high": 22, "low": 19, "close": 21, "volume": 100}
        ]"#;
        let result = json(
            text,
            &options().with_duplicate_policy(DuplicatePolicy::KeepFirst),
        )
        .expect("import");
        assert_eq!(result.bars.len(), 2);
        assert_eq!(result.bars[0].close(), 11.0);
        assert_eq!(result.report.duplicates_removed, 1);
        assert_eq!(result.report.rows_skipped_total, 0);
    }

    #[test]
    fn json_structure_and_syntax_errors_are_reported() {
        let missing = r#"[{"time": 1700000000, "open": 10}]"#;
        match json(missing, &options()) {
            Err(ImportError::MissingColumns { missing }) => {
                assert_eq!(missing, vec!["high", "low", "close", "volume"]);
            }
            other => panic!("unexpected result {other:?}"),
        }

        for bad_root in ["42", "\"text\"", "{\"a\": 1}", "null", "true"] {
            assert!(
                matches!(
                    json(bad_root, &options()),
                    Err(ImportError::InvalidStructure(_))
                ),
                "expected invalid structure for {bad_root}"
            );
        }
        assert!(matches!(
            json("{not json", &options()),
            Err(ImportError::Json(_))
        ));
        assert!(matches!(
            json("[] trailing", &options()),
            Err(ImportError::Json(_))
        ));
        let mixed = r#"[{"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}, [1700000060, 10, 12, 9, 11, 100]]"#;
        assert!(matches!(
            json(mixed, &options()),
            Err(ImportError::InvalidStructure(_))
        ));
        let scalar_row = r#"[{"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}, 5]"#;
        assert!(matches!(
            json(scalar_row, &options()),
            Err(ImportError::InvalidStructure(_))
        ));
        let short_row = r#"[[1700000000, 10, 12]]"#;
        let result = json(short_row, &options()).expect("short rows are skipped");
        assert!(result.bars.is_empty());
        assert_eq!(result.report.rows_skipped_total, 1);
        assert_eq!(
            result.report.rows_skipped[0].reason,
            SkipReason::MissingField { column: "low" }
        );
    }

    #[test]
    fn json_limits_and_cancellation_are_enforced() {
        let text = r#"[
            {"time": 1700000000, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100},
            {"time": 1700000060, "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}
        ]"#;
        assert!(matches!(
            json(text, &options().with_max_rows(1)),
            Err(ImportError::TooManyRows { max_rows: 1 })
        ));
        let token = CancelToken::new();
        token.cancel();
        assert!(matches!(
            import_json(text.as_bytes(), &options(), &token),
            Err(ImportError::Cancelled)
        ));
        let calls = Cell::new(0usize);
        let flag = || {
            let count = calls.get();
            calls.set(count + 1);
            count >= 1
        };
        assert!(matches!(
            import_json(text.as_bytes(), &options(), &flag),
            Err(ImportError::Cancelled)
        ));
    }

    #[test]
    fn auto_format_sniffs_json_and_csv() {
        let json_text = "  \n[{\"time\":1700000000,\"open\":10,\"high\":12,\"low\":9,\"close\":11,\"volume\":100}]";
        let result = reader(json_text, &options()).expect("json auto");
        assert_eq!(result.bars.len(), 1);
        let csv_text = format!("{HEADER}1700000000,10,12,9,11,100\n");
        let result = reader(&csv_text, &options()).expect("csv auto");
        assert_eq!(result.bars.len(), 1);
        let json_object = r#"{"bars": [{"time":1700000000,"open":10,"high":12,"low":9,"close":11,"volume":100}]}"#;
        assert_eq!(
            reader(json_object, &options())
                .expect("object auto")
                .bars
                .len(),
            1
        );
        // Explicit formats bypass sniffing.
        assert!(matches!(
            reader(&csv_text, &options().with_format(ImportFormat::Json)),
            Err(ImportError::Json(_))
        ));
        assert!(matches!(
            reader(json_text, &options().with_format(ImportFormat::Csv)),
            Err(ImportError::Csv { .. }) | Err(ImportError::MissingColumns { .. })
        ));
    }

    #[test]
    fn auto_sniff_keeps_csv_line_numbers_across_large_leading_whitespace() {
        // More leading whitespace than one BufReader fill (8 KiB): 9000 newlines.
        let prefix = "\n".repeat(9000);
        let body = format!("{HEADER}1700000000,10,12,9,11,100\nbad,10,12,9,11,100\n");
        let text = format!("{prefix}{body}");
        let auto = reader(&text, &options()).expect("auto import");
        let direct = import_csv(text.as_bytes(), &options(), &|| false).expect("csv import");
        assert_eq!(auto.bars, direct.bars);
        assert_eq!(auto.bars.len(), 1);
        // 9000 blank lines -> header on line 9001, good row on 9002, bad row on 9003.
        assert_eq!(direct.report.rows_skipped[0].line, 9003);
        assert_eq!(auto.report.rows_skipped[0].line, 9003);
        assert_eq!(auto.report.rows_read, 2);
        assert_eq!(auto.report.headers, direct.report.headers);
        assert_eq!(auto.report.rows_skipped_total, 1);

        // Leading spaces without newlines keep the same physical line number too.
        let spaces = format!("{}{HEADER}bad,10,12,9,11,100\n", " ".repeat(10_000));
        let auto = reader(&spaces, &options()).expect("auto import");
        let direct = import_csv(spaces.as_bytes(), &options(), &|| false).expect("csv import");
        assert_eq!(auto.report.rows_skipped[0].line, 2);
        assert_eq!(direct.report.rows_skipped[0].line, 2);

        // A JSON document with large leading whitespace still sniffs as JSON.
        let json_text = format!(
            "{}{}",
            " \n".repeat(5000),
            r#"[{"time":1700000000,"open":10,"high":12,"low":9,"close":11,"volume":100}]"#
        );
        let auto = reader(&json_text, &options()).expect("auto json");
        assert_eq!(auto.bars.len(), 1);
    }

    #[test]
    fn options_builders_and_defaults_are_stable() {
        let options = options();
        assert_eq!(options.format, ImportFormat::Auto);
        assert!(options.column_map.is_none());
        assert_eq!(options.timestamp_unit, TimestampUnit::Auto);
        assert_eq!(options.duplicate_policy, DuplicatePolicy::KeepLatest);
        assert_eq!(options.max_rows, DEFAULT_MAX_IMPORT_ROWS);
        let custom = options
            .with_format(ImportFormat::Json)
            .with_column_map(ColumnMap::default())
            .with_timestamp_unit(TimestampUnit::Millis)
            .with_duplicate_policy(DuplicatePolicy::Reject)
            .with_max_rows(10);
        assert_eq!(custom.format, ImportFormat::Json);
        assert_eq!(custom.column_map, Some(ColumnMap::default()));
        assert_eq!(custom.timestamp_unit, TimestampUnit::Millis);
        assert_eq!(custom.duplicate_policy, DuplicatePolicy::Reject);
        assert_eq!(custom.max_rows, 10);
    }

    #[test]
    fn skip_reasons_display_clearly() {
        assert_eq!(
            SkipReason::MissingField { column: "volume" }.to_string(),
            "missing field 'volume'"
        );
        assert_eq!(
            SkipReason::InvalidTimestamp.to_string(),
            "invalid timestamp"
        );
        assert_eq!(
            SkipReason::InvalidNumber { column: "open" }.to_string(),
            "invalid number in 'open'"
        );
        assert_eq!(
            SkipReason::DuplicateTimestamp.to_string(),
            "duplicate timestamp"
        );
        assert!(
            SkipReason::InvalidBar(BarError::NegativeVolume)
                .to_string()
                .contains("volume")
        );
    }

    fn synthetic_csv(rows: usize) -> String {
        let mut text = String::with_capacity(rows * 48 + 40);
        text.push_str(HEADER);
        for index in 0..rows {
            let time = 1_700_000_000i64 + index as i64 * 60;
            let base = 100.0 + (index % 1000) as f64 * 0.01;
            text.push_str(&format!(
                "{time},{base:.2},{:.2},{:.2},{:.2},{}\n",
                base + 0.5,
                base - 0.5,
                base + 0.25,
                10 + index % 50
            ));
        }
        text
    }

    fn synthetic_json(rows: usize) -> String {
        let mut text = String::with_capacity(rows * 96 + 16);
        text.push('[');
        for index in 0..rows {
            if index > 0 {
                text.push(',');
            }
            let time = 1_700_000_000i64 + index as i64 * 60;
            let base = 100.0 + (index % 1000) as f64 * 0.01;
            text.push_str(&format!(
                "{{\"time\":{time},\"open\":{base:.2},\"high\":{:.2},\"low\":{:.2},\"close\":{:.2},\"volume\":{}}}",
                base + 0.5,
                base - 0.5,
                base + 0.25,
                10 + index % 50
            ));
        }
        text.push(']');
        text
    }

    #[test]
    fn csv_import_of_100k_rows_is_fast() {
        let rows = 100_000usize;
        let text = synthetic_csv(rows);
        let started = Instant::now();
        let result = csv(&text, &options()).expect("import");
        let elapsed = started.elapsed();
        eprintln!("csv 100k rows import: {elapsed:?}");
        assert_eq!(result.bars.len(), rows);
        assert_eq!(result.report.rows_read, rows);
        assert_eq!(result.report.rows_skipped_total, 0);
        assert_eq!(result.bars[0].time(), 1_700_000_000_000);
        assert_eq!(
            result.bars[rows - 1].time(),
            1_700_000_000_000 + (rows as i64 - 1) * 60_000
        );
        if cfg!(debug_assertions) {
            assert!(
                elapsed.as_secs() < 20,
                "debug CSV import too slow: {elapsed:?}"
            );
        } else {
            assert!(
                elapsed.as_secs_f64() <= 2.0,
                "release CSV import too slow: {elapsed:?}"
            );
        }
    }

    #[test]
    fn json_import_of_100k_rows_is_fast() {
        let rows = 100_000usize;
        let text = synthetic_json(rows);
        let started = Instant::now();
        let result = json(&text, &options()).expect("import");
        let elapsed = started.elapsed();
        eprintln!("json 100k rows import: {elapsed:?}");
        assert_eq!(result.bars.len(), rows);
        assert_eq!(result.report.rows_read, rows);
        assert_eq!(result.report.rows_skipped_total, 0);
        if cfg!(debug_assertions) {
            assert!(
                elapsed.as_secs() < 40,
                "debug JSON import too slow: {elapsed:?}"
            );
        } else {
            assert!(
                elapsed.as_secs_f64() <= 2.0,
                "release JSON import too slow: {elapsed:?}"
            );
        }
    }
}
