//! Incremental indicator runtime: study cache, bounded job queue, backpressure and cancellation.
//!
//! The runtime is a single-owner state machine used from the UI/composition thread. It caches one
//! incremental state per (indicator, series, settings) key, appends newly closed bars without
//! recomputing closed history, previews a provisional forming bar through a state snapshot, and
//! recomputes from scratch whenever history is replaced. Heavy jobs can be queued (bounded) and
//! cancelled when a newer revision for the same study supersedes them.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ochart_core::{ClosedBar, FormingBar, SeriesKey};
use ochart_sdk::{IndicatorError, IndicatorOutput, PlotSeries, StudySettings};

use crate::builtins::{BuiltinCatalog, IncrementalStudy};

/// Cooperative cancellation flag shared between the runtime and callers/workers.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Creates a fresh, uncancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests cancellation; running computations stop at the next bar boundary.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Error returned by runtime operations.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeError {
    /// Study computation or validation failed.
    Indicator(IndicatorError),
    /// The operation was cancelled; cached state was left unchanged.
    Cancelled,
    /// The bounded job queue is full (backpressure).
    QueueFull {
        /// Configured queue capacity.
        capacity: usize,
    },
    /// The runtime configuration is invalid.
    InvalidConfig(String),
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Indicator(error) => write!(formatter, "indicator error: {error}"),
            Self::Cancelled => formatter.write_str("computation cancelled"),
            Self::QueueFull { capacity } => write!(
                formatter,
                "indicator job queue is full (capacity {capacity})"
            ),
            Self::InvalidConfig(message) => write!(formatter, "invalid runtime config: {message}"),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<IndicatorError> for RuntimeError {
    fn from(error: IndicatorError) -> Self {
        Self::Indicator(error)
    }
}

/// Bounds of the runtime's study cache and pending job queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeConfig {
    cache_capacity: usize,
    queue_capacity: usize,
}

impl RuntimeConfig {
    /// Creates a configuration; both capacities must be at least one.
    pub const fn new(cache_capacity: usize, queue_capacity: usize) -> Self {
        Self {
            cache_capacity,
            queue_capacity,
        }
    }

    /// Maximum number of cached (indicator, series, settings) studies.
    pub const fn cache_capacity(&self) -> usize {
        self.cache_capacity
    }

    /// Maximum number of pending queued compute jobs.
    pub const fn queue_capacity(&self) -> usize {
        self.queue_capacity
    }
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            cache_capacity: 64,
            queue_capacity: 32,
        }
    }
}

/// Monotonic identifier of a submitted job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(u64);

impl JobId {
    /// Raw numeric value of the identifier.
    pub const fn value(self) -> u64 {
        self.0
    }
}

/// Identity of one cached study computation.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyRequest {
    indicator_id: String,
    series: SeriesKey,
    settings: StudySettings,
}

impl StudyRequest {
    /// Creates a study request for `indicator_id` on `series` with `settings`.
    pub fn new(
        indicator_id: impl Into<String>,
        series: SeriesKey,
        settings: StudySettings,
    ) -> Self {
        Self {
            indicator_id: indicator_id.into(),
            series,
            settings,
        }
    }

    /// Built-in indicator id, for example `"sma"`.
    pub fn indicator_id(&self) -> &str {
        &self.indicator_id
    }

    /// Series the study is computed on.
    pub fn series(&self) -> &SeriesKey {
        &self.series
    }

    /// Study settings (the cache key includes them).
    pub fn settings(&self) -> &StudySettings {
        &self.settings
    }
}

/// Small result of an incremental or full `apply` call.
///
/// Full plot arrays stay in the runtime cache and are read through [`IndicatorRuntime::plot`] or
/// cloned with [`IndicatorRuntime::output`]; this summary carries only the last closed values,
/// the provisional forming values and whether history was recomputed.
#[derive(Debug, Clone, PartialEq)]
pub struct StudySummary {
    revision: u64,
    closed_bars: usize,
    last_closed: Vec<f64>,
    forming: Option<Vec<f64>>,
    recomputed: bool,
    new_bars_applied: usize,
}

impl StudySummary {
    /// Series revision this summary was computed for.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Number of closed bars covered by the cached study.
    pub const fn closed_bars(&self) -> usize {
        self.closed_bars
    }

    /// Last closed value of each plot, in descriptor plot order (NaN when no closed bar exists).
    pub fn last_closed(&self) -> &[f64] {
        &self.last_closed
    }

    /// Provisional values including the current forming bar, in descriptor plot order.
    pub fn forming(&self) -> Option<&[f64]> {
        self.forming.as_deref()
    }

    /// Whether the runtime recomputed closed history from scratch instead of reusing cache state.
    pub const fn recomputed(&self) -> bool {
        self.recomputed
    }

    /// Number of newly closed bars consumed by this call.
    pub const fn new_bars_applied(&self) -> usize {
        self.new_bars_applied
    }
}

/// Outcome of one queued job.
#[derive(Debug, Clone, PartialEq)]
pub enum JobOutcome {
    /// The job completed and its study is cached.
    Completed {
        /// Job identifier.
        job_id: JobId,
        /// Cache summary of the completed study.
        summary: StudySummary,
    },
    /// The job was cancelled before or during computation; cache was not updated.
    Cancelled {
        /// Job identifier.
        job_id: JobId,
    },
    /// The job failed with an indicator or runtime error.
    Failed {
        /// Job identifier.
        job_id: JobId,
        /// Failure reason.
        error: RuntimeError,
    },
}

impl JobOutcome {
    /// Identifier of the job this outcome belongs to.
    pub const fn job_id(&self) -> JobId {
        match self {
            Self::Completed { job_id, .. }
            | Self::Cancelled { job_id }
            | Self::Failed { job_id, .. } => *job_id,
        }
    }
}

struct QueuedJob {
    id: JobId,
    request: StudyRequest,
    revision: u64,
    bars: Arc<Vec<ClosedBar>>,
    forming: Option<FormingBar>,
    token: CancelToken,
}

struct StudyEntry {
    request: StudyRequest,
    revision: u64,
    closed_len: usize,
    last_closed: Option<ClosedBar>,
    state: Box<dyn IncrementalStudy>,
    values: Vec<Vec<f64>>,
    forming_cache: Option<(FormingBar, Vec<f64>)>,
    last_used: u64,
}

enum ApplyPlan {
    Reuse(usize),
    Append(usize),
    Rebuild(Option<usize>),
}

/// Incremental study runtime with a bounded LRU cache and bounded, cancellable job queue.
pub struct IndicatorRuntime {
    catalog: BuiltinCatalog,
    config: RuntimeConfig,
    entries: Vec<StudyEntry>,
    pending: VecDeque<QueuedJob>,
    outcomes: VecDeque<JobOutcome>,
    next_job_id: u64,
    tick: u64,
}

impl IndicatorRuntime {
    /// Creates a runtime with the built-in study catalog and validates `config`.
    pub fn new(config: RuntimeConfig) -> Result<Self, RuntimeError> {
        if config.cache_capacity == 0 {
            return Err(RuntimeError::InvalidConfig(
                "cache_capacity must be at least 1".to_owned(),
            ));
        }
        if config.queue_capacity == 0 {
            return Err(RuntimeError::InvalidConfig(
                "queue_capacity must be at least 1".to_owned(),
            ));
        }
        let catalog = BuiltinCatalog::new().map_err(RuntimeError::Indicator)?;
        Ok(Self {
            catalog,
            config,
            entries: Vec::new(),
            pending: VecDeque::new(),
            outcomes: VecDeque::new(),
            next_job_id: 0,
            tick: 0,
        })
    }

    /// Built-in study catalog used by this runtime.
    pub fn catalog(&self) -> &BuiltinCatalog {
        &self.catalog
    }

    /// Runtime configuration.
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    /// Number of studies currently cached.
    pub fn cached_studies(&self) -> usize {
        self.entries.len()
    }

    /// Number of jobs waiting in the bounded queue.
    pub fn pending_jobs(&self) -> usize {
        self.pending.len()
    }

    /// Applies a series snapshot to the cached study, returning a compact summary.
    ///
    /// The closed bars are treated as append-only history:
    /// - the same revision and bar count reuses the cache and only refreshes the forming preview;
    /// - a longer snapshot whose previous last closed bar is unchanged is applied incrementally
    ///   (revision may stay equal, or may increase by exactly the number of appended bars);
    /// - anything else (history replacement, shorter history, changed prefix anchor) recomputes
    ///   from scratch. Callers that replace or refetch history may also call
    ///   [`Self::invalidate_series`] explicitly.
    ///
    /// Any pending queued job for the same request is cancelled (superseded).
    pub fn apply(
        &mut self,
        request: &StudyRequest,
        revision: u64,
        bars: &[ClosedBar],
        forming: Option<&FormingBar>,
    ) -> Result<StudySummary, RuntimeError> {
        self.supersede_pending(request);
        self.apply_internal(request, revision, bars, forming, None)
    }

    /// Same as [`Self::apply`] but checks `token` between bars and returns
    /// [`RuntimeError::Cancelled`] without changing cached state if cancelled.
    pub fn apply_with_token(
        &mut self,
        request: &StudyRequest,
        revision: u64,
        bars: &[ClosedBar],
        forming: Option<&FormingBar>,
        token: &CancelToken,
    ) -> Result<StudySummary, RuntimeError> {
        self.supersede_pending(request);
        self.apply_internal(request, revision, bars, forming, Some(token))
    }

    /// Submits a compute job to the bounded queue.
    ///
    /// A pending job for the same request is cancelled and replaced (its token is cancelled and
    /// a [`JobOutcome::Cancelled`] outcome is recorded). Returns [`RuntimeError::QueueFull`]
    /// when the queue is full and no pending job can be superseded.
    pub fn submit(
        &mut self,
        request: StudyRequest,
        revision: u64,
        bars: Arc<Vec<ClosedBar>>,
        forming: Option<FormingBar>,
    ) -> Result<JobId, RuntimeError> {
        self.validate_request(&request)?;
        let has_pending_same = self.pending.iter().any(|job| job.request == request);
        if !has_pending_same && self.pending.len() >= self.config.queue_capacity {
            return Err(RuntimeError::QueueFull {
                capacity: self.config.queue_capacity,
            });
        }
        self.supersede_pending(&request);
        let token = CancelToken::new();
        let id = JobId(self.next_job_id);
        self.next_job_id += 1;
        self.pending.push_back(QueuedJob {
            id,
            request,
            revision,
            bars,
            forming,
            token,
        });
        Ok(id)
    }

    /// Pops and executes the next pending job, returning its outcome.
    ///
    /// Returns `None` when the queue is empty. Cancelled jobs are skipped without touching the
    /// study cache.
    pub fn run_next(&mut self) -> Option<JobOutcome> {
        let job = self.pending.pop_front()?;
        if job.token.is_cancelled() {
            return Some(JobOutcome::Cancelled { job_id: job.id });
        }
        let outcome = match self.apply_internal(
            &job.request,
            job.revision,
            &job.bars,
            job.forming.as_ref(),
            Some(&job.token),
        ) {
            Ok(summary) => JobOutcome::Completed {
                job_id: job.id,
                summary,
            },
            Err(RuntimeError::Cancelled) => JobOutcome::Cancelled { job_id: job.id },
            Err(error) => JobOutcome::Failed {
                job_id: job.id,
                error,
            },
        };
        Some(outcome)
    }

    /// Executes up to `max_jobs` pending jobs in FIFO order.
    pub fn run_pending(&mut self, max_jobs: usize) -> Vec<JobOutcome> {
        let mut outcomes = Vec::new();
        for _ in 0..max_jobs {
            let Some(outcome) = self.run_next() else {
                break;
            };
            outcomes.push(outcome);
        }
        outcomes
    }

    /// Drains cancellation notifications recorded when pending jobs were superseded.
    ///
    /// The outcomes queue is bounded by [`RuntimeConfig::queue_capacity`]; when it is full the
    /// oldest notification is dropped so an undrained queue cannot grow without limit.
    pub fn take_outcomes(&mut self) -> Vec<JobOutcome> {
        self.outcomes.drain(..).collect()
    }

    fn push_outcome(&mut self, outcome: JobOutcome) {
        if self.outcomes.len() >= self.config.queue_capacity {
            self.outcomes.pop_front();
        }
        self.outcomes.push_back(outcome);
    }

    /// Removes all cached studies for `series` and cancels its pending jobs.
    ///
    /// Use after history replacement or refetch so the next `apply` recomputes from scratch.
    pub fn invalidate_series(&mut self, series: &SeriesKey) {
        self.entries
            .retain(|entry| entry.request.series() != series);
        let mut remaining = VecDeque::new();
        while let Some(job) = self.pending.pop_front() {
            if job.request.series() == series {
                job.token.cancel();
                self.push_outcome(JobOutcome::Cancelled { job_id: job.id });
            } else {
                remaining.push_back(job);
            }
        }
        self.pending = remaining;
    }

    /// Removes every cached study and cancels every pending job.
    pub fn invalidate_all(&mut self) {
        self.entries.clear();
        self.cancel_pending();
    }

    /// Cancels every pending job, recording [`JobOutcome::Cancelled`] for each.
    pub fn cancel_pending(&mut self) {
        while let Some(job) = self.pending.pop_front() {
            job.token.cancel();
            self.push_outcome(JobOutcome::Cancelled { job_id: job.id });
        }
    }

    /// Clones the cached plot arrays of `request` as an [`IndicatorOutput`].
    pub fn output(&self, request: &StudyRequest) -> Option<IndicatorOutput> {
        let definition = self.catalog.get(request.indicator_id())?;
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.request == *request)?;
        let plots = definition
            .descriptor()
            .plots()
            .iter()
            .zip(entry.values.iter())
            .map(|(spec, values)| PlotSeries::new(spec.id(), values.clone()))
            .collect();
        Some(IndicatorOutput::new(plots))
    }

    /// Borrows the cached closed-bar values of one plot for `request`.
    pub fn plot(&self, request: &StudyRequest, plot_id: &str) -> Option<&[f64]> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.request == *request)?;
        let definition = self.catalog.get(request.indicator_id())?;
        let plot_index = definition
            .descriptor()
            .plots()
            .iter()
            .position(|plot| plot.id() == plot_id)?;
        entry.values.get(plot_index).map(Vec::as_slice)
    }

    /// Borrows the cached provisional forming-bar values (descriptor plot order).
    pub fn forming_values(&self, request: &StudyRequest) -> Option<&[f64]> {
        self.entries
            .iter()
            .find(|entry| entry.request == *request)
            .and_then(|entry| {
                entry
                    .forming_cache
                    .as_ref()
                    .map(|(_, values)| values.as_slice())
            })
    }

    /// Revision recorded in the cache for `request`.
    pub fn cached_revision(&self, request: &StudyRequest) -> Option<u64> {
        self.entries
            .iter()
            .find(|entry| entry.request == *request)
            .map(|entry| entry.revision)
    }

    fn validate_request(&self, request: &StudyRequest) -> Result<(), RuntimeError> {
        if self.catalog.get(request.indicator_id()).is_none() {
            return Err(RuntimeError::Indicator(IndicatorError::new(format!(
                "unknown built-in indicator '{}'",
                request.indicator_id()
            ))));
        }
        let _ = self
            .catalog
            .create_state(request.indicator_id(), request.settings())?;
        Ok(())
    }

    fn supersede_pending(&mut self, request: &StudyRequest) {
        let mut remaining = VecDeque::new();
        while let Some(job) = self.pending.pop_front() {
            if job.request == *request {
                job.token.cancel();
                self.push_outcome(JobOutcome::Cancelled { job_id: job.id });
            } else {
                remaining.push_back(job);
            }
        }
        self.pending = remaining;
    }

    fn apply_internal(
        &mut self,
        request: &StudyRequest,
        revision: u64,
        bars: &[ClosedBar],
        forming: Option<&FormingBar>,
        token: Option<&CancelToken>,
    ) -> Result<StudySummary, RuntimeError> {
        if token.is_some_and(CancelToken::is_cancelled) {
            return Err(RuntimeError::Cancelled);
        }
        self.validate_request(request)?;
        let plot_count = self
            .catalog
            .get(request.indicator_id())
            .map(|definition| definition.descriptor().plots().len())
            .unwrap_or(0);

        let existing = self
            .entries
            .iter()
            .position(|entry| entry.request == *request);
        let plan = self.plan_apply(existing, revision, bars);
        let mut recomputed = false;
        let mut new_bars_applied = 0usize;
        self.tick += 1;
        let tick = self.tick;

        let index = match plan {
            ApplyPlan::Reuse(index) => {
                let entry = &mut self.entries[index];
                entry.last_used = tick;
                index
            }
            ApplyPlan::Append(index) => {
                let entry = &mut self.entries[index];
                entry.last_used = tick;
                let old_len = entry.closed_len;
                let backup = entry.state.snapshot();
                let backup_forming = entry.forming_cache.clone();
                entry.forming_cache = None;
                let mut scratch = vec![f64::NAN; plot_count];
                for bar in &bars[old_len..] {
                    if token.is_some_and(CancelToken::is_cancelled) {
                        entry.state = backup;
                        for values in &mut entry.values {
                            values.truncate(old_len);
                        }
                        entry.forming_cache = backup_forming;
                        return Err(RuntimeError::Cancelled);
                    }
                    entry.state.update(bar);
                    entry.state.write_values(&mut scratch);
                    for (values, value) in entry.values.iter_mut().zip(scratch.iter()) {
                        values.push(*value);
                    }
                }
                entry.revision = revision;
                entry.closed_len = bars.len();
                entry.last_closed = bars.last().copied();
                new_bars_applied = bars.len() - old_len;
                index
            }
            ApplyPlan::Rebuild(replace_index) => {
                recomputed = true;
                new_bars_applied = bars.len();
                let mut state = self
                    .catalog
                    .create_state(request.indicator_id(), request.settings())?;
                let mut values: Vec<Vec<f64>> = (0..plot_count)
                    .map(|_| Vec::with_capacity(bars.len()))
                    .collect();
                let mut scratch = vec![f64::NAN; plot_count];
                for bar in bars {
                    if token.is_some_and(CancelToken::is_cancelled) {
                        return Err(RuntimeError::Cancelled);
                    }
                    state.update(bar);
                    state.write_values(&mut scratch);
                    for (series, value) in values.iter_mut().zip(scratch.iter()) {
                        series.push(*value);
                    }
                }
                let entry = StudyEntry {
                    request: request.clone(),
                    revision,
                    closed_len: bars.len(),
                    last_closed: bars.last().copied(),
                    state,
                    values,
                    forming_cache: None,
                    last_used: tick,
                };
                if let Some(index) = replace_index {
                    self.entries[index] = entry;
                    index
                } else {
                    if self.entries.len() >= self.config.cache_capacity
                        && let Some(evict) = self
                            .entries
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, entry)| entry.last_used)
                            .map(|(position, _)| position)
                    {
                        self.entries.remove(evict);
                    }
                    self.entries.push(entry);
                    self.entries.len() - 1
                }
            }
        };

        let forming_values = match forming {
            None => {
                self.entries[index].forming_cache = None;
                None
            }
            Some(forming_bar) => {
                let entry = &mut self.entries[index];
                let cached = entry
                    .forming_cache
                    .as_ref()
                    .filter(|(cached_bar, _)| cached_bar == forming_bar)
                    .map(|(_, values)| values.clone());
                match cached {
                    Some(values) => Some(values),
                    None => {
                        let closed = ClosedBar::new(
                            forming_bar.time(),
                            forming_bar.open(),
                            forming_bar.high(),
                            forming_bar.low(),
                            forming_bar.close(),
                            forming_bar.volume(),
                        )
                        .map_err(|error| {
                            RuntimeError::Indicator(IndicatorError::new(error.to_string()))
                        })?;
                        let mut preview = entry.state.snapshot();
                        preview.update(&closed);
                        let mut scratch = vec![f64::NAN; plot_count];
                        preview.write_values(&mut scratch);
                        entry.forming_cache = Some((*forming_bar, scratch.clone()));
                        Some(scratch)
                    }
                }
            }
        };

        let entry = &self.entries[index];
        let last_closed = entry
            .values
            .iter()
            .map(|series| series.last().copied().unwrap_or(f64::NAN))
            .collect();
        Ok(StudySummary {
            revision,
            closed_bars: entry.closed_len,
            last_closed,
            forming: forming_values,
            recomputed,
            new_bars_applied,
        })
    }

    fn plan_apply(&self, existing: Option<usize>, revision: u64, bars: &[ClosedBar]) -> ApplyPlan {
        let Some(index) = existing else {
            return ApplyPlan::Rebuild(None);
        };
        let entry = &self.entries[index];
        let len = bars.len();
        if len == entry.closed_len
            && revision == entry.revision
            && bars.last().copied() == entry.last_closed
        {
            return ApplyPlan::Reuse(index);
        }
        let anchor_ok = entry.closed_len == 0
            || (len > entry.closed_len
                && bars.get(entry.closed_len - 1).copied() == entry.last_closed);
        let revision_ok = revision == entry.revision
            || revision.checked_sub(entry.revision)
                == len.checked_sub(entry.closed_len).map(|delta| delta as u64);
        if len > entry.closed_len && anchor_ok && revision_ok {
            ApplyPlan::Append(index)
        } else {
            ApplyPlan::Rebuild(Some(index))
        }
    }
}

impl fmt::Debug for IndicatorRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IndicatorRuntime")
            .field("config", &self.config)
            .field("cached_studies", &self.entries.len())
            .field("pending_jobs", &self.pending.len())
            .field("next_job_id", &self.next_job_id)
            .finish()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::BuiltinCatalog;
    use ochart_core::Timeframe;
    use ochart_sdk::InputValue;

    fn series() -> SeriesKey {
        SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series")
    }

    fn bar(index: i64, close: f64) -> ClosedBar {
        ClosedBar::new(index * 60_000, close, close + 1.0, close - 1.0, close, 10.0).expect("bar")
    }

    fn request(id: &str) -> StudyRequest {
        let catalog = BuiltinCatalog::new().expect("catalog");
        let settings = StudySettings::from_defaults(catalog.get(id).expect("builtin").descriptor());
        StudyRequest::new(id, series(), settings)
    }

    fn runtime() -> IndicatorRuntime {
        IndicatorRuntime::new(RuntimeConfig::default()).expect("runtime")
    }

    fn with_period(id: &str, period: i64) -> StudyRequest {
        let base = request(id);
        let settings = base
            .settings()
            .clone()
            .with_value("period", InputValue::Int(period));
        StudyRequest::new(id, series(), settings)
    }

    fn outputs_match(left: &IndicatorOutput, right: &IndicatorOutput) -> bool {
        left.plots().len() == right.plots().len()
            && left.plots().iter().zip(right.plots()).all(|(a, b)| {
                a.plot_id() == b.plot_id()
                    && a.values().len() == b.values().len()
                    && a.values()
                        .iter()
                        .zip(b.values())
                        .all(|(x, y)| (x.is_nan() && y.is_nan()) || x == y)
            })
    }

    #[test]
    fn config_validation_rejects_zero_capacities() {
        assert!(matches!(
            IndicatorRuntime::new(RuntimeConfig::new(0, 4)),
            Err(RuntimeError::InvalidConfig(_))
        ));
        assert!(matches!(
            IndicatorRuntime::new(RuntimeConfig::new(4, 0)),
            Err(RuntimeError::InvalidConfig(_))
        ));
    }

    #[test]
    fn full_build_then_incremental_append_and_reuse() {
        let mut runtime = runtime();
        let request = with_period("sma", 3);
        let bars = vec![bar(0, 1.0), bar(1, 2.0), bar(2, 3.0)];
        let first = runtime
            .apply(&request, 1, &bars, None)
            .expect("first apply");
        assert!(first.recomputed());
        assert_eq!(first.new_bars_applied(), 3);
        assert_eq!(first.closed_bars(), 3);
        assert_eq!(first.last_closed(), &[2.0]);

        let reuse = runtime
            .apply(&request, 1, &bars, None)
            .expect("reuse apply");
        assert!(!reuse.recomputed());
        assert_eq!(reuse.new_bars_applied(), 0);

        // Append one bar, revision bumped by one.
        let mut more = bars.clone();
        more.push(bar(3, 4.0));
        let append = runtime
            .apply(&request, 2, &more, None)
            .expect("append apply");
        assert!(!append.recomputed());
        assert_eq!(append.new_bars_applied(), 1);
        assert_eq!(append.closed_bars(), 4);
        assert_eq!(append.last_closed(), &[3.0]);

        // Values match a fresh full compute.
        let catalog = BuiltinCatalog::new().expect("catalog");
        let study = request.settings();
        let expected = catalog
            .get("sma")
            .expect("sma")
            .compute(&more, study)
            .expect("batch");
        let output = runtime.output(&request).expect("cached output");
        assert!(outputs_match(&output, &expected));
        let cached_plot = runtime.plot(&request, "sma").expect("cached plot");
        let expected_plot = expected.plot("sma").expect("plot").values();
        assert_eq!(cached_plot.len(), expected_plot.len());
        assert!(cached_plot[0].is_nan() && cached_plot[1].is_nan());
        assert_eq!(&cached_plot[2..], &[2.0, 3.0]);
        assert_eq!(&expected_plot[2..], &[2.0, 3.0]);
    }

    #[test]
    fn period_twenty_sma_is_correct_after_incremental_append() {
        let mut runtime = runtime();
        let request = request("sma");
        let bars: Vec<ClosedBar> = (0..25)
            .map(|index| bar(index, 100.0 + index as f64))
            .collect();
        runtime.apply(&request, 0, &bars[..22], None).expect("seed");
        let summary = runtime.apply(&request, 3, &bars, None).expect("append");
        assert!(!summary.recomputed());
        assert_eq!(summary.new_bars_applied(), 3);
        let expected = (100.0 + 5.0 + 100.0 + 24.0) / 2.0;
        assert!((summary.last_closed()[0] - expected).abs() < 1e-12);
    }

    #[test]
    fn history_replacement_recomputes_from_scratch() {
        let mut runtime = runtime();
        let request = with_period("sma", 5);
        let mut bars: Vec<ClosedBar> = (0..10).map(|index| bar(index, 10.0)).collect();
        runtime.apply(&request, 1, &bars, None).expect("initial");
        // Replace history with same length but new prices and a new revision.
        for (index, slot) in bars.iter_mut().enumerate() {
            *slot = bar(index as i64, 50.0 + index as f64);
        }
        let summary = runtime.apply(&request, 2, &bars, None).expect("replace");
        assert!(summary.recomputed());
        let catalog = BuiltinCatalog::new().expect("catalog");
        let expected = catalog
            .get("sma")
            .expect("sma")
            .compute(&bars, request.settings())
            .expect("batch");
        assert!(outputs_match(
            &runtime.output(&request).expect("output"),
            &expected
        ));
        assert_eq!(summary.last_closed(), &[57.0]);

        // Invalidate also forces a rebuild even with the same revision.
        runtime.invalidate_series(&series());
        assert_eq!(runtime.cached_studies(), 0);
        let summary = runtime.apply(&request, 2, &bars, None).expect("rebuild");
        assert!(summary.recomputed());
    }

    #[test]
    fn changed_prefix_anchor_forces_rebuild_even_when_longer() {
        let mut runtime = runtime();
        let request = request("sma");
        let bars: Vec<ClosedBar> = (0..5).map(|index| bar(index, 10.0)).collect();
        runtime.apply(&request, 1, &bars, None).expect("initial");
        let mut replaced: Vec<ClosedBar> = bars.clone();
        replaced[4] = bar(4, 99.0); // tail of cached prefix changed
        replaced.push(bar(5, 12.0));
        let summary = runtime
            .apply(&request, 3, &replaced, None)
            .expect("replace+append");
        assert!(summary.recomputed());
        assert_eq!(summary.new_bars_applied(), 6);
    }

    #[test]
    fn forming_preview_is_provisional_and_cached() {
        let mut runtime = runtime();
        let request = request("sma");
        let bars: Vec<ClosedBar> = (0..20)
            .map(|index| bar(index, 100.0 + index as f64))
            .collect();
        let forming =
            FormingBar::new(20 * 60_000, 130.0, 131.0, 129.0, 130.0, 5.0).expect("forming");
        let with_forming = runtime
            .apply(&request, 0, &bars, Some(&forming))
            .expect("with forming");
        let forming_values = with_forming.forming().expect("forming values");
        // Seed mean = mean(100..119) = 109.5; with forming close 130 the 20-bar window drops 100
        // and holds 101..119 plus 130.
        let window_sum: f64 = (101..=119).map(|value| value as f64).sum();
        let expected = (window_sum + 130.0) / 20.0;
        assert!((forming_values[0] - expected).abs() < 1e-12);
        assert_eq!(runtime.forming_values(&request), Some(forming_values));
        let closed_only = runtime
            .apply(&request, 0, &bars, None)
            .expect("without forming");
        assert_eq!(closed_only.last_closed()[0], with_forming.last_closed()[0]);
        assert!(closed_only.forming().is_none());
        assert!(runtime.forming_values(&request).is_none());

        // A changed forming bar refreshes the preview without touching closed values.
        let revised =
            FormingBar::new(20 * 60_000, 130.0, 141.0, 129.0, 140.0, 5.0).expect("forming");
        let revised_summary = runtime
            .apply(&request, 0, &bars, Some(&revised))
            .expect("revised forming");
        assert_eq!(revised_summary.last_closed(), closed_only.last_closed());
        let expected_revised = (window_sum + 140.0) / 20.0;
        assert!((revised_summary.forming().expect("forming")[0] - expected_revised).abs() < 1e-12);
    }

    #[test]
    fn settings_are_part_of_the_cache_key() {
        let mut runtime = runtime();
        let base = with_period("sma", 5);
        let custom = with_period("sma", 3);
        let bars: Vec<ClosedBar> = (0..10)
            .map(|index| bar(index, index as f64 + 1.0))
            .collect();
        let base_summary = runtime.apply(&base, 1, &bars, None).expect("base");
        let custom_summary = runtime.apply(&custom, 1, &bars, None).expect("custom");
        assert_eq!(runtime.cached_studies(), 2);
        // Base period 5 over closes 6..10; custom period 3 over closes 8..10.
        assert!((base_summary.last_closed()[0] - 8.0).abs() < 1e-12);
        assert!((custom_summary.last_closed()[0] - 9.0).abs() < 1e-12);
    }

    #[test]
    fn bounded_queue_backpressure_and_supersede_cancellation() {
        let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(4, 2)).expect("runtime");
        let sma = request("sma");
        let ema = request("ema");
        let rsi = request("rsi");
        let bars = Arc::new(vec![bar(0, 10.0), bar(1, 11.0)]);

        let first = runtime
            .submit(sma.clone(), 1, Arc::clone(&bars), None)
            .expect("first queued");
        let second = runtime
            .submit(ema.clone(), 1, Arc::clone(&bars), None)
            .expect("second queued");
        assert_eq!(runtime.pending_jobs(), 2);
        let overflow = runtime
            .submit(rsi.clone(), 1, Arc::clone(&bars), None)
            .expect_err("queue is full");
        assert_eq!(overflow, RuntimeError::QueueFull { capacity: 2 });

        // Superseding the pending sma job replaces it in place and records a cancellation.
        let superseding = runtime
            .submit(sma.clone(), 2, Arc::clone(&bars), None)
            .expect("supersede pending");
        assert_eq!(superseding.value(), first.value() + 2);
        assert_eq!(runtime.pending_jobs(), 2);
        let cancelled = runtime.take_outcomes();
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled[0].job_id(), first);
        assert!(matches!(cancelled[0], JobOutcome::Cancelled { .. }));

        let outcomes = runtime.run_pending(10);
        assert_eq!(outcomes.len(), 2);
        assert!(
            outcomes
                .iter()
                .all(|outcome| matches!(outcome, JobOutcome::Completed { .. }))
        );
        assert!(outcomes.iter().any(|outcome| outcome.job_id() == second));
        assert!(
            outcomes
                .iter()
                .any(|outcome| outcome.job_id() == superseding)
        );
        assert_eq!(runtime.cached_studies(), 2);
        assert_eq!(runtime.cached_revision(&sma), Some(2));

        // The queue is empty again, so the previously rejected job can be submitted now.
        let third = runtime
            .submit(rsi, 1, Arc::clone(&bars), None)
            .expect("queue has room");
        let outcome = runtime.run_next().expect("rsi outcome");
        assert_eq!(outcome.job_id(), third);
        assert!(matches!(outcome, JobOutcome::Completed { .. }));
        assert_eq!(runtime.cached_studies(), 3);
    }

    #[test]
    fn direct_apply_supersedes_pending_job_for_same_study() {
        let mut runtime = runtime();
        let request = request("sma");
        let bars = vec![bar(0, 1.0), bar(1, 2.0)];
        let job = runtime
            .submit(request.clone(), 1, Arc::new(bars.clone()), None)
            .expect("submitted");
        runtime
            .apply(&request, 2, &bars, None)
            .expect("direct apply");
        assert_eq!(runtime.pending_jobs(), 0);
        let outcomes = runtime.take_outcomes();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].job_id(), job);
        assert_eq!(runtime.cached_revision(&request), Some(2));
        assert!(runtime.run_next().is_none());
    }

    #[test]
    fn cancelled_token_aborts_without_corrupting_cache() {
        let mut runtime = runtime();
        let request = with_period("sma", 5);
        let bars: Vec<ClosedBar> = (0..10).map(|index| bar(index, 10.0)).collect();
        runtime.apply(&request, 1, &bars, None).expect("initial");
        let snapshot_before = runtime.output(&request).expect("output");
        assert_eq!(snapshot_before.plot("sma").expect("plot").values()[9], 10.0);

        let token = CancelToken::new();
        token.cancel();
        let rejected = runtime
            .apply_with_token(&request, 2, &bars, None, &token)
            .expect_err("cancelled");
        assert_eq!(rejected, RuntimeError::Cancelled);
        assert!(outputs_match(
            &runtime.output(&request).expect("output"),
            &snapshot_before
        ));
        assert_eq!(runtime.cached_revision(&request), Some(1));

        // Cancelled during an incremental append rolls the state and values back.
        let mut more = bars.clone();
        more.push(bar(10, 20.0));
        let append_token = CancelToken::new();
        append_token.cancel();
        let rejected = runtime
            .apply_with_token(&request, 2, &more, None, &append_token)
            .expect_err("cancelled append");
        assert_eq!(rejected, RuntimeError::Cancelled);
        let after = runtime.output(&request).expect("output");
        assert!(outputs_match(&after, &snapshot_before));
        assert_eq!(after.plot("sma").expect("plot").values().len(), 10);
        assert_eq!(runtime.cached_revision(&request), Some(1));
        // A later uncancelled append still works from the intact state.
        let summary = runtime.apply(&request, 2, &more, None).expect("append");
        assert_eq!(summary.new_bars_applied(), 1);
        assert_eq!(summary.closed_bars(), 11);
        assert_eq!(summary.last_closed(), &[12.0]);
    }

    #[test]
    fn cache_capacity_evicts_least_recently_used() {
        let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(2, 8)).expect("runtime");
        let sma = request("sma");
        let ema = request("ema");
        let rsi = request("rsi");
        let bars = vec![bar(0, 10.0), bar(1, 11.0)];
        runtime.apply(&sma, 1, &bars, None).expect("sma");
        runtime.apply(&ema, 1, &bars, None).expect("ema");
        // Touch sma so ema becomes least recently used.
        runtime.apply(&sma, 1, &bars, None).expect("touch sma");
        runtime.apply(&rsi, 1, &bars, None).expect("rsi");
        assert_eq!(runtime.cached_studies(), 2);
        assert!(runtime.output(&sma).is_some());
        assert!(runtime.output(&rsi).is_some());
        assert!(runtime.output(&ema).is_none());
    }

    #[test]
    fn unknown_indicator_and_bad_settings_fail_cleanly() {
        let mut runtime = runtime();
        let bars = vec![bar(0, 10.0)];
        let unknown = StudyRequest::new("nope", series(), StudySettings::new());
        let error = runtime
            .apply(&unknown, 1, &bars, None)
            .expect_err("unknown");
        assert!(matches!(error, RuntimeError::Indicator(_)));
        let bad_macd = StudyRequest::new(
            "macd",
            series(),
            request("macd")
                .settings()
                .clone()
                .with_value("fast_period", InputValue::Int(30)),
        );
        let error = runtime
            .apply(&bad_macd, 1, &bars, None)
            .expect_err("bad macd");
        assert!(matches!(error, RuntimeError::Indicator(_)));
        let error = runtime
            .submit(
                StudyRequest::new("nope", series(), StudySettings::new()),
                1,
                Arc::new(bars),
                None,
            )
            .expect_err("unknown submit");
        assert!(matches!(error, RuntimeError::Indicator(_)));
    }

    #[test]
    fn invalidate_series_cancels_pending_jobs_of_that_series() {
        let mut runtime = runtime();
        let sma = request("sma");
        let bars = Arc::new(vec![bar(0, 10.0)]);
        runtime.apply(&sma, 1, &bars, None).expect("seed");
        let job = runtime
            .submit(sma.clone(), 2, Arc::clone(&bars), None)
            .expect("queued");
        runtime.invalidate_series(&series());
        assert_eq!(runtime.cached_studies(), 0);
        assert_eq!(runtime.pending_jobs(), 0);
        let outcomes = runtime.take_outcomes();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].job_id(), job);
    }

    #[test]
    fn outcomes_queue_is_bounded_by_queue_capacity() {
        let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(4, 2)).expect("runtime");
        let request = with_period("sma", 5);
        let bars = Arc::new(vec![bar(0, 10.0), bar(1, 11.0)]);
        let job1 = runtime
            .submit(request.clone(), 1, Arc::clone(&bars), None)
            .expect("job 1");
        let job2 = runtime
            .submit(request.clone(), 2, Arc::clone(&bars), None)
            .expect("job 2");
        let job3 = runtime
            .submit(request.clone(), 3, Arc::clone(&bars), None)
            .expect("job 3");
        let job4 = runtime
            .submit(request.clone(), 4, Arc::clone(&bars), None)
            .expect("job 4");
        let job5 = runtime
            .submit(request.clone(), 5, Arc::clone(&bars), None)
            .expect("job 5");
        assert_eq!(job1.value() + 4, job5.value());
        assert_eq!(runtime.pending_jobs(), 1);
        // Four supersessions produced four cancellations, but the outcomes queue is capped at 2
        // and keeps the two most recent notifications (for jobs 3 and 4).
        let outcomes = runtime.take_outcomes();
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0].job_id(), job3);
        assert_eq!(outcomes[1].job_id(), job4);
        let _ = (job1, job2);
        assert!(runtime.take_outcomes().is_empty());
    }

    #[test]
    fn cancelled_append_restores_forming_cache_and_state() {
        let mut runtime = runtime();
        let request = with_period("sma", 5);
        let bars: Vec<ClosedBar> = (0..12)
            .map(|index| bar(index, 10.0 + index as f64))
            .collect();
        let forming = FormingBar::new(12 * 60_000, 22.0, 23.0, 21.0, 22.4, 5.0).expect("forming");
        runtime
            .apply(&request, 1, &bars, Some(&forming))
            .expect("seed with forming");
        let forming_before = runtime
            .forming_values(&request)
            .expect("cached forming values")
            .to_vec();
        let output_before = runtime.output(&request).expect("output");

        let mut more = bars.clone();
        more.push(bar(12, 30.0));
        let token = CancelToken::new();
        token.cancel();
        let rejected = runtime
            .apply_with_token(&request, 2, &more, Some(&forming), &token)
            .expect_err("cancelled append");
        assert_eq!(rejected, RuntimeError::Cancelled);
        assert!(outputs_match(
            &runtime.output(&request).expect("output after cancel"),
            &output_before
        ));
        assert_eq!(runtime.cached_revision(&request), Some(1));
        assert_eq!(
            runtime.forming_values(&request),
            Some(forming_before.as_slice())
        );
    }

    #[test]
    fn runtime_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<IndicatorRuntime>();
    }
}
