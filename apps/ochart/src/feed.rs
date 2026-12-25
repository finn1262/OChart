//! Background data worker for demo history, watchlist quotes, CSV/JSON import/preview and
//! imported dataset loading.
//!
//! One named worker thread owns every data-layer job. The UI thread only sends requests and
//! drains result messages from a bounded set of channel messages; it never blocks on data
//! generation, file reading or parsing. Live venue adapters (Phase B2) plug into the same worker
//! contract.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_data::{
    CancelToken as DataCancelToken, DetectedTimestampUnit, ImportOptions, demo_bars, import_reader,
    load_dataset, save_imported_dataset,
};

use crate::probe::{WorkHook, WorkKind};
use crate::state::{DEMO_VENUE, ImportPreview, ImportSummary, Quote};

/// Re-exported cooperative cancellation token used by import jobs.
pub type CancelToken = DataCancelToken;

/// Requests sent from the UI thread to the data worker.
pub enum WorkerRequest {
    /// Generate deterministic demo history for one pane.
    History {
        /// Application request identifier; stale results are discarded.
        job_id: u64,
        /// Target pane slot in `0..MAX_PANES`.
        pane: usize,
        /// Series key to generate.
        series: SeriesKey,
        /// Number of closed bars.
        bars: usize,
        /// Deterministic as-of timestamp.
        end_time_ms: i64,
    },
    /// Sample deterministic demo bars to produce watchlist quotes.
    Quotes {
        /// Symbols to sample.
        symbols: Vec<String>,
        /// Number of 1m bars used for the last/previous close.
        bars: usize,
        /// Deterministic as-of timestamp.
        end_time_ms: i64,
    },
    /// Import a CSV/JSON file and save it as a dataset.
    Import {
        /// Application request identifier; stale results are discarded.
        job_id: u64,
        /// Source file path.
        path: PathBuf,
        /// Import options (format, optional column map, timestamp unit, duplicate policy).
        options: ImportOptions,
        /// Dataset name to write.
        dataset_name: String,
        /// Target datasets directory.
        datasets_dir: PathBuf,
        /// Cooperative cancel flag.
        cancel: CancelToken,
    },
    /// Parse a CSV/JSON file and return the first valid rows plus the validation report.
    ImportPreview {
        /// Request identifier.
        job_id: u64,
        /// Source file path.
        path: PathBuf,
        /// Import options.
        options: ImportOptions,
    },
    /// Load an imported `.ochb` dataset into a pane.
    LoadDataset {
        /// Request identifier.
        job_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Dataset name under the datasets directory.
        dataset: String,
        /// Datasets directory.
        datasets_dir: PathBuf,
    },
    /// Stop the worker thread after earlier requests finish.
    Shutdown,
}

/// Results sent from the data worker back to the UI thread.
pub enum WorkerMessage {
    /// Demo history generated for a pane.
    HistoryDone {
        /// Matching request identifier.
        job_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Series key that was generated.
        series: SeriesKey,
        /// Closed bars in ascending order.
        bars: Vec<ClosedBar>,
        /// Deterministic provisional forming bar for the current bucket.
        forming: Option<FormingBar>,
        /// Generation time on the worker in milliseconds.
        elapsed_ms: u128,
    },
    /// Watchlist quotes sampled.
    QuotesDone {
        /// Quote updates keyed by symbol.
        quotes: Vec<(String, Quote)>,
    },
    /// Import job finished (success or failure summary).
    ImportDone {
        /// Matching request identifier.
        job_id: u64,
        /// Summary of the import.
        summary: ImportSummary,
    },
    /// Import preview finished.
    ImportPreviewDone {
        /// Matching request identifier.
        job_id: u64,
        /// Preview or an error message.
        result: Result<ImportPreview, String>,
    },
    /// Dataset load finished.
    DatasetLoaded {
        /// Matching request identifier.
        job_id: u64,
        /// Target pane slot.
        pane: usize,
        /// Dataset name.
        dataset: String,
        /// Closed bars or an error message.
        result: Result<Vec<ClosedBar>, String>,
    },
}

/// Computes the last price and percent change from two closes.
pub fn quote_from_closes(previous: f64, last: f64) -> Quote {
    let change_percent = if previous.is_finite() && previous > 0.0 && last.is_finite() {
        (last - previous) / previous * 100.0
    } else {
        0.0
    };
    Quote {
        last,
        change_percent,
    }
}

fn sample_quotes(symbols: &[String], bars: usize, end_time_ms: i64) -> Vec<(String, Quote)> {
    let mut updates = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let Ok(key) = SeriesKey::new(DEMO_VENUE, symbol.as_str(), Timeframe::M1) else {
            continue;
        };
        let series = demo_bars(&key, bars.max(2), end_time_ms);
        let Some(last) = series.last() else {
            continue;
        };
        let previous = if series.len() >= 2 {
            series[series.len() - 2].close()
        } else {
            last.open()
        };
        updates.push((symbol.clone(), quote_from_closes(previous, last.close())));
    }
    updates
}

/// Human-readable label of a detected timestamp unit.
pub fn detected_unit_label(unit: Option<DetectedTimestampUnit>) -> String {
    match unit {
        Some(DetectedTimestampUnit::Seconds) => String::from("seconds"),
        Some(DetectedTimestampUnit::Millis) => String::from("milliseconds"),
        Some(DetectedTimestampUnit::Micros) => String::from("microseconds"),
        Some(DetectedTimestampUnit::Iso8601) => String::from("ISO-8601"),
        None => String::from("unknown (set a timestamp unit)"),
    }
}

/// Runs a CSV/JSON import on the calling thread and saves the dataset.
///
/// Never panics on untrusted input: all failures are reported in the returned summary.
pub fn run_import(
    hook: &dyn WorkHook,
    path: &Path,
    options: &ImportOptions,
    dataset_name: &str,
    datasets_dir: &Path,
    cancel: &CancelToken,
) -> ImportSummary {
    hook.on_work(WorkKind::Import);
    let mut summary = ImportSummary {
        ok: false,
        dataset: dataset_name.to_owned(),
        saved_path: String::new(),
        bars: 0,
        rows_read: 0,
        rows_accepted: 0,
        rows_skipped: 0,
        duplicates_removed: 0,
        detected_unit: String::from("unknown"),
        skipped_details: Vec::new(),
        error: None,
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) => {
            summary.error = Some(format!("cannot open file: {error}"));
            return summary;
        }
    };
    let result = match import_reader(file, options, cancel) {
        Ok(result) => result,
        Err(error) => {
            summary.error = Some(error.to_string());
            return summary;
        }
    };
    let report = &result.report;
    summary.rows_read = report.rows_read;
    summary.rows_accepted = report.rows_accepted;
    summary.rows_skipped = report.rows_skipped_total;
    summary.duplicates_removed = report.duplicates_removed;
    summary.detected_unit = detected_unit_label(report.detected_unit);
    summary.bars = result.bars.len();
    summary.skipped_details = report
        .rows_skipped
        .iter()
        .take(8)
        .map(|row| format!("line {}: {}", row.line, row.reason))
        .collect();
    if result.bars.is_empty() {
        summary.error = Some(format!(
            "no valid rows found ({} rows read, {} skipped)",
            report.rows_read, report.rows_skipped_total
        ));
        return summary;
    }
    match save_imported_dataset(datasets_dir, dataset_name, &result.bars) {
        Ok(saved) => {
            summary.ok = true;
            summary.saved_path = saved.ochb_path.display().to_string();
            summary
        }
        Err(error) => {
            summary.error = Some(format!("dataset save failed: {error}"));
            summary
        }
    }
}

/// Runs import parsing on the calling thread without saving anything, returning the first valid
/// rows and the validation report for the Import dialog preview.
pub fn run_import_preview(
    hook: &dyn WorkHook,
    path: &Path,
    options: &ImportOptions,
) -> Result<ImportPreview, String> {
    hook.on_work(WorkKind::ImportPreview);
    let file = File::open(path).map_err(|error| format!("cannot open file: {error}"))?;
    let result = import_reader(file, options, &|| false).map_err(|error| error.to_string())?;
    let report = &result.report;
    let rows = result.bars.iter().take(5).cloned().collect();
    Ok(ImportPreview {
        headers: report.headers.clone(),
        header_detected: report.header_detected,
        detected_unit: detected_unit_label(report.detected_unit),
        rows,
        rows_read: report.rows_read,
        rows_accepted: report.rows_accepted,
        rows_skipped: report.rows_skipped_total,
        duplicates_removed: report.duplicates_removed,
        skipped_details: report
            .rows_skipped
            .iter()
            .take(8)
            .map(|row| format!("line {}: {}", row.line, row.reason))
            .collect(),
    })
}

fn worker_loop(
    receiver: Receiver<WorkerRequest>,
    sender: Sender<WorkerMessage>,
    hook: Arc<dyn WorkHook>,
) {
    while let Ok(request) = receiver.recv() {
        match request {
            WorkerRequest::History {
                job_id,
                pane,
                series,
                bars,
                end_time_ms,
            } => {
                let started = Instant::now();
                hook.on_work(WorkKind::History);
                let closed = demo_bars(&series, bars, end_time_ms);
                // The demo feed publishes closed history only: ochart-data's standalone
                // `demo_forming` helper is seeded independently and is not continuous with
                // `demo_bars`, so attaching it to a generated series would stretch the price
                // scale. Live forming bars arrive with live venue feeds in Phase B2.
                let forming: Option<FormingBar> = None;
                let message = WorkerMessage::HistoryDone {
                    job_id,
                    pane,
                    series,
                    bars: closed,
                    forming,
                    elapsed_ms: started.elapsed().as_millis(),
                };
                if sender.send(message).is_err() {
                    break;
                }
            }
            WorkerRequest::Quotes {
                symbols,
                bars,
                end_time_ms,
            } => {
                hook.on_work(WorkKind::Quotes);
                let quotes = sample_quotes(&symbols, bars, end_time_ms);
                if sender.send(WorkerMessage::QuotesDone { quotes }).is_err() {
                    break;
                }
            }
            WorkerRequest::Import {
                job_id,
                path,
                options,
                dataset_name,
                datasets_dir,
                cancel,
            } => {
                let summary = run_import(
                    hook.as_ref(),
                    &path,
                    &options,
                    &dataset_name,
                    &datasets_dir,
                    &cancel,
                );
                if sender
                    .send(WorkerMessage::ImportDone { job_id, summary })
                    .is_err()
                {
                    break;
                }
            }
            WorkerRequest::ImportPreview {
                job_id,
                path,
                options,
            } => {
                let result = run_import_preview(hook.as_ref(), &path, &options);
                if sender
                    .send(WorkerMessage::ImportPreviewDone { job_id, result })
                    .is_err()
                {
                    break;
                }
            }
            WorkerRequest::LoadDataset {
                job_id,
                pane,
                dataset,
                datasets_dir,
            } => {
                hook.on_work(WorkKind::Dataset);
                let result =
                    load_dataset(&datasets_dir, &dataset).map_err(|error| error.to_string());
                if sender
                    .send(WorkerMessage::DatasetLoaded {
                        job_id,
                        pane,
                        dataset,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
            WorkerRequest::Shutdown => break,
        }
    }
}

/// Owns the data worker thread and its channels.
pub struct FeedManager {
    sender: Sender<WorkerRequest>,
    receiver: Receiver<WorkerMessage>,
    pending: usize,
    handle: Option<JoinHandle<()>>,
    hook: Arc<dyn WorkHook>,
}

impl FeedManager {
    /// Spawns the named `ochart-data` worker thread.
    pub fn spawn(hook: Arc<dyn WorkHook>) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<WorkerRequest>();
        let (result_tx, result_rx) = mpsc::channel::<WorkerMessage>();
        let worker_hook = Arc::clone(&hook);
        let handle = thread::Builder::new()
            .name(String::from("ochart-data"))
            .spawn(move || worker_loop(request_rx, result_tx, worker_hook))
            .map_err(|error| format!("failed to spawn data worker thread: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            pending: 0,
            handle: Some(handle),
            hook,
        })
    }

    /// Submits a demo history request; returns false when the worker has stopped.
    pub fn request_history(
        &mut self,
        job_id: u64,
        pane: usize,
        series: SeriesKey,
        bars: usize,
        end_time_ms: i64,
    ) -> bool {
        let sent = self
            .sender
            .send(WorkerRequest::History {
                job_id,
                pane,
                series,
                bars,
                end_time_ms,
            })
            .is_ok();
        if sent {
            self.pending += 1;
        }
        sent
    }

    /// Submits a watchlist quote sampling request.
    pub fn request_quotes(&mut self, symbols: Vec<String>, bars: usize, end_time_ms: i64) -> bool {
        if symbols.is_empty() {
            return true;
        }
        let sent = self
            .sender
            .send(WorkerRequest::Quotes {
                symbols,
                bars,
                end_time_ms,
            })
            .is_ok();
        if sent {
            self.pending += 1;
        }
        sent
    }

    /// Submits an import job.
    pub fn request_import(
        &mut self,
        job_id: u64,
        path: PathBuf,
        options: ImportOptions,
        dataset_name: String,
        datasets_dir: PathBuf,
        cancel: CancelToken,
    ) -> bool {
        let sent = self
            .sender
            .send(WorkerRequest::Import {
                job_id,
                path,
                options,
                dataset_name,
                datasets_dir,
                cancel,
            })
            .is_ok();
        if sent {
            self.pending += 1;
        }
        sent
    }

    /// Submits an import preview job.
    pub fn request_import_preview(
        &mut self,
        job_id: u64,
        path: PathBuf,
        options: ImportOptions,
    ) -> bool {
        let sent = self
            .sender
            .send(WorkerRequest::ImportPreview {
                job_id,
                path,
                options,
            })
            .is_ok();
        if sent {
            self.pending += 1;
        }
        sent
    }

    /// Submits a dataset load job.
    pub fn request_dataset(
        &mut self,
        job_id: u64,
        pane: usize,
        dataset: String,
        datasets_dir: PathBuf,
    ) -> bool {
        let sent = self
            .sender
            .send(WorkerRequest::LoadDataset {
                job_id,
                pane,
                dataset,
                datasets_dir,
            })
            .is_ok();
        if sent {
            self.pending += 1;
        }
        sent
    }

    /// Drains all finished worker messages without blocking.
    pub fn poll(&mut self) -> Vec<WorkerMessage> {
        let messages: Vec<WorkerMessage> = self.receiver.try_iter().collect();
        self.pending = self.pending.saturating_sub(messages.len());
        messages
    }

    /// Number of jobs submitted but not yet received.
    pub fn pending_jobs(&self) -> usize {
        self.pending
    }

    /// Work hook installed on the worker (exposed for diagnostics/tests).
    pub fn hook(&self) -> &Arc<dyn WorkHook> {
        &self.hook
    }
}

impl Drop for FeedManager {
    fn drop(&mut self) {
        let _ = self.sender.send(WorkerRequest::Shutdown);
        // Do not join while an import could still be reading a large file: dropping the handle
        // detaches the worker, which exits after the current request sees Shutdown.
        let _ = self.handle.take();
    }
}
