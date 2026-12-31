//! OChart data layer.
//!
//! This crate owns the local data stack that sits between adapters and the chart: bar
//! normalization, deterministic UTC aggregation of closed and forming bars, a revisioned series
//! cache, the columnar `.ochb` bar file format, streaming CSV/JSON import with validation
//! reports and dataset storage, gap detection and history merging, and a deterministic synthetic
//! demo data generator. It depends only on `ochart-core`, `serde` and `serde_json` and never on
//! UI, rendering, platform, storage or network crates.
//!
//! Data invariants enforced across every module:
//!
//! - Stored timestamps are UTC epoch milliseconds representing bar open time.
//! - Closed history is strictly ascending with unique timestamps and finite OHLCV values.
//! - Forming bars are provisional, never enter closed history, and are finalized by a closed bar
//!   with the same timestamp exactly once.
//! - Untrusted input (import files, `.ochb` files, dataset names) is validated against explicit
//!   limits and produces typed errors instead of panics.

#![forbid(unsafe_code)]

pub mod aggregate;
mod cancel;
mod crc32;
pub mod demo;
pub mod gap;
pub mod import;
mod normalize;
pub mod ochb;
pub mod range;
pub mod series;
pub mod tick;

pub use aggregate::{
    AggregationError, aggregate_closed, aggregate_closed_with_session, aggregate_with_forming,
    aggregate_with_forming_and_session, can_aggregate, try_aggregate_closed,
    try_aggregate_closed_with_session, try_aggregate_with_forming,
    try_aggregate_with_forming_and_session,
};
pub use cancel::{CancelFlag, CancelToken};
pub use demo::{DEMO_MAX_BARS, demo_bars, demo_forming};
pub use gap::{Gap, MergeConflict, MergePolicy, MergeReport, detect_gaps, merge_history};
pub use import::{
    ColumnMap, DATASET_SCHEMA_VERSION, DatasetError, DatasetMetadata, DetectedTimestampUnit,
    DuplicatePolicy, ImportError, ImportFormat, ImportOptions, ImportReport, ImportResult,
    SavedDataset, SkipReason, SkippedRow, TimestampUnit, import_csv, import_json, import_reader,
    load_dataset, read_dataset_metadata, save_imported_dataset,
};
pub use normalize::{NormalizationReport, NormalizedHistory, normalize_closed_bars};
pub use ochb::{
    MAX_FILE_BYTES, MAX_ROWS_PER_SEGMENT, MAX_SEGMENTS, MAX_TOTAL_ROWS, OCHB_FORMAT_VERSION,
    OchbError, OchbWriter, read_ochb, write_ochb,
};
pub use range::{
    RangeBarBuilder, RangeBuildError, RangeHistory, RangeUpdate, build_aligned_range_bars,
    build_range_history,
};
pub use series::{
    AppliedUpdate, ApplyOutcome, DEFAULT_MAX_BARS_PER_SERIES, HistoryOutcome, RejectReason,
    SeriesSnapshot, SeriesStore, SeriesStoreError,
};
pub use tick::{
    TICK_DEDUPE_MEMORY, TickBarBuilder, TickBuildError, TickHistory, TickUpdate,
    build_aligned_tick_bars, build_tick_history, sorted_unique_trades,
};
