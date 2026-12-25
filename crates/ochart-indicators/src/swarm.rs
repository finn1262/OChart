//! Deterministic compute swarm for independent study jobs.
//!
//! The swarm is a deterministic, offline orchestrator (no LLM or network access): an orchestrator
//! admits work items inside a deterministic work-unit budget, producer agent threads execute the
//! items with bounded concurrency, retries and timeouts, a separate reviewer agent independently
//! recomputes and verifies every result, and failed worker attempts fall back to a single worker
//! running in the orchestrator thread. Every attempt and review is recorded in structured logs
//! with duration and cost units. Work-unit cost is one unit per started [`WORK_UNIT_BARS`] bars.
//!
//! Results, findings, errors and skipped item ids are deterministic and sorted by item id; log
//! order and timing fields reflect the actual thread execution.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use ochart_core::ClosedBar;
use ochart_sdk::{IndicatorDefinition, IndicatorError, IndicatorOutput, PlotSeries};

use crate::builtins::{BuiltinCatalog, create_incremental_study};
use crate::runtime::StudyRequest;

/// Number of bars represented by one deterministic work unit.
pub const WORK_UNIT_BARS: u64 = 1_000;

/// Relative tolerance used by the reviewer when comparing recomputed study plots.
pub const REVIEW_RELATIVE_TOLERANCE: f64 = 1e-9;

/// Error returned when the swarm cannot be constructed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmError {
    message: String,
}

impl SwarmError {
    /// Creates a swarm error with a human-readable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The human-readable error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SwarmError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SwarmError {}

impl From<IndicatorError> for SwarmError {
    fn from(error: IndicatorError) -> Self {
        Self::new(error.to_string())
    }
}

/// Configuration of a [`ComputeSwarm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmConfig {
    max_workers: usize,
    work_budget_units: u64,
    task_timeout_ms: u64,
    max_retries: u32,
    reviewer_sample: usize,
}

impl Default for SwarmConfig {
    fn default() -> Self {
        Self {
            max_workers: 4,
            work_budget_units: 100_000,
            task_timeout_ms: 30_000,
            max_retries: 1,
            reviewer_sample: 1,
        }
    }
}

impl SwarmConfig {
    /// Sets the maximum number of concurrent producer workers (must be at least 1).
    pub fn with_max_workers(mut self, max_workers: usize) -> Self {
        self.max_workers = max_workers;
        self
    }

    /// Sets the deterministic work budget in work units (one unit per started 1000 bars).
    pub const fn with_work_budget_units(mut self, work_budget_units: u64) -> Self {
        self.work_budget_units = work_budget_units;
        self
    }

    /// Sets the per-attempt timeout in milliseconds (must be at least 1).
    pub const fn with_task_timeout_ms(mut self, task_timeout_ms: u64) -> Self {
        self.task_timeout_ms = task_timeout_ms;
        self
    }

    /// Sets the number of retries after the first failed or timed-out producer attempt.
    pub const fn with_max_retries(mut self, max_retries: u32) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// Sets the reviewer sampling period: values of 0 or 1 review every item, larger values review
    /// every n-th item by input position (positions 0, n, 2n, ...).
    pub const fn with_reviewer_sample(mut self, reviewer_sample: usize) -> Self {
        self.reviewer_sample = reviewer_sample;
        self
    }

    /// Maximum concurrent producer workers.
    pub const fn max_workers(&self) -> usize {
        self.max_workers
    }

    /// Total deterministic work-unit budget.
    pub const fn work_budget_units(&self) -> u64 {
        self.work_budget_units
    }

    /// Per-attempt timeout in milliseconds.
    pub const fn task_timeout_ms(&self) -> u64 {
        self.task_timeout_ms
    }

    /// Retries allowed after the first attempt.
    pub const fn max_retries(&self) -> u32 {
        self.max_retries
    }

    /// Reviewer sampling period.
    pub const fn reviewer_sample(&self) -> usize {
        self.reviewer_sample
    }
}

/// One independent study job: request, series revision and the shared closed-bar snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyTask {
    request: StudyRequest,
    revision: u64,
    bars: Arc<Vec<ClosedBar>>,
}

impl StudyTask {
    /// Creates a study task over a shared closed-bar snapshot.
    pub fn new(request: StudyRequest, revision: u64, bars: Arc<Vec<ClosedBar>>) -> Self {
        Self {
            request,
            revision,
            bars,
        }
    }

    /// Study request (indicator, series and settings).
    pub fn request(&self) -> &StudyRequest {
        &self.request
    }

    /// Series revision the snapshot belongs to.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Shared closed bars the study is computed over.
    pub fn bars(&self) -> &[ClosedBar] {
        &self.bars
    }

    /// Deterministic work cost: one unit per started [`WORK_UNIT_BARS`] bars, minimum one.
    pub fn cost_units(&self) -> u64 {
        (self.bars.len() as u64).div_ceil(WORK_UNIT_BARS).max(1)
    }
}

/// Identified study task handed to producer agents.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkItem {
    id: u64,
    task: StudyTask,
    cost_units: u64,
}

impl WorkItem {
    /// Creates a work item for `task` with caller-chosen identifier `id`.
    pub fn new(id: u64, task: StudyTask) -> Self {
        let cost_units = task.cost_units();
        Self {
            id,
            task,
            cost_units,
        }
    }

    /// Caller-chosen item identifier (results and findings are sorted by it).
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// The study task to execute.
    pub fn task(&self) -> &StudyTask {
        &self.task
    }

    /// Deterministic work cost in work units.
    pub const fn cost_units(&self) -> u64 {
        self.cost_units
    }
}

/// Execution backend for the swarm: producers compute, reviewers verify independently.
///
/// The default backend is [`StudyExecutor`] (built-in studies). Tests and future external study
/// backends can inject faults or alternative verification through this trait.
pub trait SwarmExecutor: Send + Sync {
    /// Produces the study plots for `item` on `agent_id` (1-based `attempt`).
    fn produce(
        &self,
        item: &WorkItem,
        agent_id: &str,
        attempt: u32,
    ) -> Result<Vec<PlotSeries>, String>;

    /// Independently verifies `plots` against a fresh recomputation for `item`.
    fn review(&self, item: &WorkItem, plots: &[PlotSeries]) -> Result<(), String>;

    /// Deterministic work cost charged for reviewing one item.
    fn review_cost(&self, item: &WorkItem) -> u64 {
        item.cost_units()
    }
}

/// Default swarm backend: producers run built-in incremental states, reviewers run the SDK batch
/// compute contract and compare within [`REVIEW_RELATIVE_TOLERANCE`].
#[derive(Debug)]
pub struct StudyExecutor {
    catalog: BuiltinCatalog,
}

impl StudyExecutor {
    /// Creates the built-in study executor.
    pub fn new() -> Result<Self, SwarmError> {
        Ok(Self {
            catalog: BuiltinCatalog::new()?,
        })
    }

    fn definition_for(&self, item: &WorkItem) -> Result<&dyn IndicatorDefinition, String> {
        let indicator_id = item.task().request().indicator_id();
        self.catalog
            .get(indicator_id)
            .ok_or_else(|| format!("unknown built-in indicator '{indicator_id}'"))
    }
}

impl SwarmExecutor for StudyExecutor {
    fn produce(
        &self,
        item: &WorkItem,
        _agent_id: &str,
        _attempt: u32,
    ) -> Result<Vec<PlotSeries>, String> {
        let request = item.task().request();
        let definition = self.definition_for(item)?;
        let descriptor = definition.descriptor();
        request
            .settings()
            .validate(descriptor)
            .map_err(|error| error.to_string())?;
        let mut state = create_incremental_study(request.indicator_id(), request.settings())
            .map_err(|error| error.to_string())?;
        let plot_count = descriptor.plots().len();
        let bars = item.task().bars();
        let mut values: Vec<Vec<f64>> = (0..plot_count)
            .map(|_| Vec::with_capacity(bars.len()))
            .collect();
        let mut scratch = vec![f64::NAN; plot_count];
        for bar in bars {
            state.update(bar);
            state.write_values(&mut scratch);
            for (series, value) in values.iter_mut().zip(scratch.iter()) {
                series.push(*value);
            }
        }
        let plots = descriptor
            .plots()
            .iter()
            .zip(values)
            .map(|(spec, values)| PlotSeries::new(spec.id(), values))
            .collect();
        let output = IndicatorOutput::new(plots);
        output
            .validate(descriptor, bars.len())
            .map_err(|error| error.to_string())?;
        Ok(output.plots().to_vec())
    }

    fn review(&self, item: &WorkItem, plots: &[PlotSeries]) -> Result<(), String> {
        let request = item.task().request();
        let definition = self.definition_for(item)?;
        let expected = definition
            .compute(item.task().bars(), request.settings())
            .map_err(|error| format!("reviewer recompute failed: {error}"))?;
        plots_agree(expected.plots(), plots, REVIEW_RELATIVE_TOLERANCE)
    }
}

/// Compares produced plots against expected plots, treating NaN positions as equal.
///
/// Returns a description of the first mismatch (plot id, index, values) when the data diverges
/// by more than relative_tolerance * max(|expected|, |actual|, 1), has a different plot or
/// length, or contains a non-finite actual value.
pub fn plots_agree(
    expected: &[PlotSeries],
    actual: &[PlotSeries],
    relative_tolerance: f64,
) -> Result<(), String> {
    if expected.len() != actual.len() {
        return Err(format!(
            "plot count mismatch: expected {}, got {}",
            expected.len(),
            actual.len()
        ));
    }
    for (expected_series, actual_series) in expected.iter().zip(actual) {
        if expected_series.plot_id() != actual_series.plot_id() {
            return Err(format!(
                "plot id mismatch: expected '{}', got '{}'",
                expected_series.plot_id(),
                actual_series.plot_id()
            ));
        }
        let expected_values = expected_series.values();
        let actual_values = actual_series.values();
        if expected_values.len() != actual_values.len() {
            return Err(format!(
                "plot '{}' length mismatch: expected {}, got {}",
                expected_series.plot_id(),
                expected_values.len(),
                actual_values.len()
            ));
        }
        for (index, (expected_value, actual_value)) in
            expected_values.iter().zip(actual_values).enumerate()
        {
            if expected_value.is_nan() || actual_value.is_nan() {
                if expected_value.is_nan() != actual_value.is_nan() {
                    return Err(format!(
                        "plot '{}' NaN mismatch at index {index}: expected {expected_value}, got {actual_value}",
                        expected_series.plot_id()
                    ));
                }
                continue;
            }
            if !actual_value.is_finite() {
                return Err(format!(
                    "plot '{}' has non-finite value {actual_value} at index {index}",
                    expected_series.plot_id()
                ));
            }
            let difference = (actual_value - expected_value).abs();
            let scale = expected_value.abs().max(actual_value.abs()).max(1.0);
            if difference > relative_tolerance * scale {
                return Err(format!(
                    "plot '{}' value mismatch at index {index}: expected {expected_value}, got {actual_value} (difference {difference}, tolerance {relative_tolerance})",
                    expected_series.plot_id()
                ));
            }
        }
    }
    Ok(())
}

/// Role of an agent that produced a log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRole {
    /// Computes study results.
    Producer,
    /// Independently verifies results.
    Reviewer,
}

/// Structured audit log entry for one agent attempt or review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLogEntry {
    agent_id: String,
    role: AgentRole,
    task: String,
    started_ms: u64,
    duration_ms: u64,
    cost_units: u64,
    attempts: u32,
    outcome: String,
}

impl AgentLogEntry {
    /// Agent identifier, for example "producer-1", "single-fallback" or "reviewer-1".
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    /// Whether the agent was a producer or the reviewer.
    pub const fn role(&self) -> AgentRole {
        self.role
    }

    /// Short task label (indicator@series:revision).
    pub fn task(&self) -> &str {
        &self.task
    }

    /// Milliseconds from swarm start to the attempt/review start.
    pub const fn started_ms(&self) -> u64 {
        self.started_ms
    }

    /// Measured duration of the attempt/review in milliseconds.
    pub const fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// Work units charged to the budget for this entry.
    pub const fn cost_units(&self) -> u64 {
        self.cost_units
    }

    /// Attempt number (1-based) for producer entries; 1 for reviews.
    pub const fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Outcome word: ok, error: ..., timeout, approved or rejected: ...
    pub fn outcome(&self) -> &str {
        &self.outcome
    }
}

/// Approved study result with provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkResult {
    item_id: u64,
    producer_agent: String,
    plots: Vec<PlotSeries>,
    attempts: u32,
    cost_units: u64,
    duration_ms: u64,
}

impl WorkResult {
    /// Identifier of the work item that produced this result.
    pub const fn item_id(&self) -> u64 {
        self.item_id
    }

    /// Final producer agent that succeeded.
    pub fn producer_agent(&self) -> &str {
        &self.producer_agent
    }

    /// Produced plot series in descriptor plot order.
    pub fn plots(&self) -> &[PlotSeries] {
        &self.plots
    }

    /// Attempts used by the producer.
    pub const fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Work units charged for producing the item (one attempt's item cost).
    pub const fn cost_units(&self) -> u64 {
        self.cost_units
    }

    /// Duration of the successful producing attempt in milliseconds.
    pub const fn duration_ms(&self) -> u64 {
        self.duration_ms
    }
}

/// Independent reviewer verdict for one result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFinding {
    item_id: u64,
    reviewer_agent: String,
    approved: bool,
    detail: String,
}

impl ReviewFinding {
    /// Identifier of the reviewed work item.
    pub const fn item_id(&self) -> u64 {
        self.item_id
    }

    /// Reviewer agent identifier.
    pub fn reviewer_agent(&self) -> &str {
        &self.reviewer_agent
    }

    /// Whether the reviewer approved the result.
    pub const fn approved(&self) -> bool {
        self.approved
    }

    /// "approved" or the mismatch description.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

/// Producer failure for an item that exhausted all attempts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFailure {
    item_id: u64,
    agent_id: String,
    detail: String,
}

impl ItemFailure {
    /// Identifier of the failed work item.
    pub const fn item_id(&self) -> u64 {
        self.item_id
    }

    /// Last agent that attempted the item.
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    /// Failure description.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

/// Complete outcome of one swarm run.
#[derive(Debug, Clone, PartialEq)]
pub struct SwarmReport {
    results: Vec<WorkResult>,
    review_findings: Vec<ReviewFinding>,
    errors: Vec<ItemFailure>,
    logs: Vec<AgentLogEntry>,
    total_cost_units: u64,
    fallback_to_single: bool,
    skipped_items: Vec<u64>,
}

impl SwarmReport {
    /// Approved results sorted by item id.
    pub fn results(&self) -> &[WorkResult] {
        &self.results
    }

    /// Reviewer findings sorted by item id (one per reviewed item).
    pub fn review_findings(&self) -> &[ReviewFinding] {
        &self.review_findings
    }

    /// Items that failed every producer attempt including single-worker fallback.
    pub fn errors(&self) -> &[ItemFailure] {
        &self.errors
    }

    /// Every producer attempt and review log entry.
    pub fn logs(&self) -> &[AgentLogEntry] {
        &self.logs
    }

    /// Sum of cost units charged across all log entries.
    pub const fn total_cost_units(&self) -> u64 {
        self.total_cost_units
    }

    /// Whether at least one item ran on the single-worker fallback path.
    pub const fn fallback_to_single(&self) -> bool {
        self.fallback_to_single
    }

    /// Item ids skipped because they did not fit in the work budget, in input order.
    pub fn skipped_items(&self) -> &[u64] {
        &self.skipped_items
    }
}

/// Deterministic compute swarm orchestrator over built-in studies.
#[derive(Debug)]
pub struct ComputeSwarm {
    config: SwarmConfig,
    executor: StudyExecutor,
}

impl ComputeSwarm {
    /// Creates a swarm after validating `config`.
    pub fn new(config: SwarmConfig) -> Result<Self, SwarmError> {
        if config.max_workers == 0 {
            return Err(SwarmError::new("max_workers must be at least 1"));
        }
        if config.task_timeout_ms == 0 {
            return Err(SwarmError::new("task_timeout_ms must be at least 1"));
        }
        Ok(Self {
            config,
            executor: StudyExecutor::new()?,
        })
    }

    /// The validated configuration.
    pub fn config(&self) -> &SwarmConfig {
        &self.config
    }

    /// Runs `items` with the built-in study executor and the configured concurrency.
    pub fn run(&self, items: Vec<WorkItem>) -> SwarmReport {
        self.run_with_executor(items, &self.executor)
    }

    /// Wraps `tasks` into work items with ids 0..tasks.len() and runs them.
    pub fn run_studies(&self, tasks: Vec<StudyTask>) -> SwarmReport {
        let items = tasks
            .into_iter()
            .enumerate()
            .map(|(index, task)| WorkItem::new(index as u64, task))
            .collect();
        self.run(items)
    }

    /// Runs `items` with an injected executor (used by deterministic fault tests).
    pub fn run_with_executor(
        &self,
        items: Vec<WorkItem>,
        executor: &dyn SwarmExecutor,
    ) -> SwarmReport {
        orchestrate(&self.config, &items, executor)
    }

    /// Single-agent baseline: one producer agent computes and reviews every item sequentially
    /// with the same budget, retry and reviewer sampling policy (no parallel threads).
    pub fn run_single(&self, items: &[WorkItem]) -> SwarmReport {
        run_inline(
            &self.config,
            items,
            &self.executor,
            "single-producer",
            "single-reviewer",
            false,
        )
    }
}

fn task_label(item: &WorkItem) -> String {
    let request = item.task().request();
    format!(
        "{}@{}.{}:r{}",
        request.indicator_id(),
        request.series().venue(),
        request.series().symbol(),
        item.task().revision()
    )
}

struct Admission {
    admitted: Vec<bool>,
    reviewed: Vec<bool>,
    skipped: Vec<u64>,
}

fn admit(config: &SwarmConfig, items: &[WorkItem], executor: &dyn SwarmExecutor) -> Admission {
    // Retries + first attempt + one single-worker fallback attempt.
    let max_attempts = u64::from(config.max_retries).saturating_add(2);
    let mut admitted = vec![false; items.len()];
    let mut reviewed = vec![false; items.len()];
    let mut skipped = Vec::new();
    let mut reserved = 0u64;
    for (index, item) in items.iter().enumerate() {
        let review = config.reviewer_sample <= 1 || index % config.reviewer_sample == 0;
        let review_cost = if review {
            executor.review_cost(item)
        } else {
            0
        };
        let estimate = item
            .cost_units()
            .saturating_mul(max_attempts)
            .saturating_add(review_cost);
        if reserved.saturating_add(estimate) > config.work_budget_units {
            skipped.push(item.id());
            continue;
        }
        reserved = reserved.saturating_add(estimate);
        admitted[index] = true;
        reviewed[index] = review;
    }
    Admission {
        admitted,
        reviewed,
        skipped,
    }
}

fn make_log(
    agent_id: &str,
    role: AgentRole,
    task: &str,
    started_ms: u64,
    duration_ms: u64,
    charge: (u64, u32),
    outcome: String,
) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent_id.to_owned(),
        role,
        task: task.to_owned(),
        started_ms,
        duration_ms,
        cost_units: charge.0,
        attempts: charge.1,
        outcome,
    }
}

fn elapsed_ms(start: Instant, swarm_start: Instant) -> u64 {
    u64::try_from(start.duration_since(swarm_start).as_millis()).unwrap_or(u64::MAX)
}

fn since_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn schedule_after_failure(
    attempt: u32,
    max_attempts: u32,
    to_start: &mut VecDeque<usize>,
    fallback_queue: &mut VecDeque<usize>,
    item_index: usize,
) {
    if attempt < max_attempts {
        to_start.push_back(item_index);
    } else {
        fallback_queue.push_back(item_index);
    }
}

struct OutputBundle {
    results: Vec<WorkResult>,
    findings: Vec<ReviewFinding>,
    errors: Vec<ItemFailure>,
    logs: Vec<AgentLogEntry>,
    fallback_used: bool,
}

impl OutputBundle {
    fn new() -> Self {
        Self {
            results: Vec::new(),
            findings: Vec::new(),
            errors: Vec::new(),
            logs: Vec::new(),
            fallback_used: false,
        }
    }

    fn into_report(mut self, skipped: Vec<u64>) -> SwarmReport {
        self.results.sort_by_key(WorkResult::item_id);
        self.findings.sort_by_key(ReviewFinding::item_id);
        self.errors.sort_by_key(ItemFailure::item_id);
        let total_cost_units = self.logs.iter().map(AgentLogEntry::cost_units).sum();
        SwarmReport {
            results: self.results,
            review_findings: self.findings,
            errors: self.errors,
            logs: self.logs,
            total_cost_units,
            fallback_to_single: self.fallback_used,
            skipped_items: skipped,
        }
    }
}

/// Sequential single-worker execution (baseline and spawn-failure fallback).
fn run_inline(
    config: &SwarmConfig,
    items: &[WorkItem],
    executor: &dyn SwarmExecutor,
    producer_id: &str,
    reviewer_id: &str,
    mark_fallback: bool,
) -> SwarmReport {
    let swarm_start = Instant::now();
    let admission = admit(config, items, executor);
    let max_attempts = config.max_retries.saturating_add(1);
    let mut bundle = OutputBundle::new();
    bundle.fallback_used = mark_fallback;
    for (index, item) in items.iter().enumerate() {
        if !admission.admitted[index] {
            continue;
        }
        let reviewed = admission.reviewed[index];
        let task = task_label(item);
        let mut attempts = 0u32;
        loop {
            attempts = attempts.saturating_add(1);
            let started = Instant::now();
            let result = executor.produce(item, producer_id, attempts);
            let duration = since_ms(started);
            let started_ms = elapsed_ms(started, swarm_start);
            match result {
                Ok(plots) => {
                    bundle.logs.push(make_log(
                        producer_id,
                        AgentRole::Producer,
                        &task,
                        started_ms,
                        duration,
                        (item.cost_units(), attempts),
                        "ok".to_owned(),
                    ));
                    if reviewed {
                        let review_start = Instant::now();
                        let verdict = executor.review(item, &plots);
                        let review_duration = since_ms(review_start);
                        let review_started = elapsed_ms(review_start, swarm_start);
                        let review_cost = executor.review_cost(item);
                        let (approved, detail) = match verdict {
                            Ok(()) => (true, "approved".to_owned()),
                            Err(detail) => (false, detail),
                        };
                        let outcome = if approved {
                            "approved".to_owned()
                        } else {
                            format!("rejected: {detail}")
                        };
                        bundle.logs.push(make_log(
                            reviewer_id,
                            AgentRole::Reviewer,
                            &task,
                            review_started,
                            review_duration,
                            (review_cost, 1),
                            outcome,
                        ));
                        bundle.findings.push(ReviewFinding {
                            item_id: item.id(),
                            reviewer_agent: reviewer_id.to_owned(),
                            approved,
                            detail: detail.clone(),
                        });
                        if approved {
                            bundle.results.push(WorkResult {
                                item_id: item.id(),
                                producer_agent: producer_id.to_owned(),
                                plots,
                                attempts,
                                cost_units: item.cost_units(),
                                duration_ms: duration,
                            });
                        }
                    } else {
                        bundle.results.push(WorkResult {
                            item_id: item.id(),
                            producer_agent: producer_id.to_owned(),
                            plots,
                            attempts,
                            cost_units: item.cost_units(),
                            duration_ms: duration,
                        });
                    }
                    break;
                }
                Err(detail) => {
                    bundle.logs.push(make_log(
                        producer_id,
                        AgentRole::Producer,
                        &task,
                        started_ms,
                        duration,
                        (item.cost_units(), attempts),
                        format!("error: {detail}"),
                    ));
                    if attempts >= max_attempts {
                        bundle.errors.push(ItemFailure {
                            item_id: item.id(),
                            agent_id: producer_id.to_owned(),
                            detail,
                        });
                        break;
                    }
                }
            }
        }
    }
    bundle.into_report(admission.skipped)
}

struct WorkerAssignment {
    item_index: usize,
    item: WorkItem,
    attempt: u32,
    swarm_start: Instant,
}

struct ProduceOutcome {
    worker_index: usize,
    item_index: usize,
    attempt: u32,
    agent_id: String,
    result: Result<Vec<PlotSeries>, String>,
    started_ms: u64,
    duration_ms: u64,
}

struct WorkerSlot {
    agent_id: String,
    sender: mpsc::Sender<WorkerAssignment>,
    busy: bool,
    timed_out: Option<(usize, u32)>,
}

struct InFlight {
    worker_index: usize,
    item_index: usize,
    attempt: u32,
    sent_ms: u64,
    deadline: Instant,
}

struct ReviewJob {
    item: WorkItem,
    plots: Vec<PlotSeries>,
    producer_agent: String,
    attempts: u32,
    produce_duration_ms: u64,
    review_cost: u64,
}

struct ReviewOutcome {
    finding: ReviewFinding,
    log: AgentLogEntry,
    result: Option<WorkResult>,
}

fn orchestrate(
    config: &SwarmConfig,
    items: &[WorkItem],
    executor: &dyn SwarmExecutor,
) -> SwarmReport {
    let admission = admit(config, items, executor);
    let admitted_count = admission.admitted.iter().filter(|value| **value).count();
    if admitted_count == 0 {
        return OutputBundle::new().into_report(admission.skipped);
    }
    let swarm_start = Instant::now();
    let timeout = Duration::from_millis(config.task_timeout_ms);
    let max_attempts = config.max_retries.saturating_add(1);
    // Always spawn the configured concurrency limit: items admitted later or retried after a
    // timeout may need an idle worker even when fewer items were admitted than workers.
    let worker_count = config.max_workers.max(1);

    let (job_senders, job_receivers): (
        Vec<mpsc::Sender<WorkerAssignment>>,
        Vec<mpsc::Receiver<WorkerAssignment>>,
    ) = (0..worker_count).map(|_| mpsc::channel()).unzip();
    let (produce_tx, produce_rx) = mpsc::channel::<ProduceOutcome>();
    let (review_tx, review_rx) = mpsc::channel::<ReviewJob>();
    let (review_done_tx, review_done_rx) = mpsc::channel::<ReviewOutcome>();

    thread::scope(|scope| {
        // Spawn the independent reviewer thread first.
        let reviewer_agent = "reviewer-1".to_owned();
        let reviewer_done = review_done_tx.clone();
        let reviewer_name = reviewer_agent.clone();
        let reviewer_spawn = thread::Builder::new()
            .name("ochart-reviewer-1".to_owned())
            .spawn_scoped(scope, move || {
                while let Ok(job) = review_rx.recv() {
                    let started = Instant::now();
                    let started_ms = elapsed_ms(started, swarm_start);
                    let verdict = executor.review(&job.item, &job.plots);
                    let duration = since_ms(started);
                    let task = task_label(&job.item);
                    let (approved, detail) = match verdict {
                        Ok(()) => (true, "approved".to_owned()),
                        Err(detail) => (false, detail),
                    };
                    let reviewer_outcome = if approved {
                        "approved".to_owned()
                    } else {
                        format!("rejected: {detail}")
                    };
                    let log = make_log(
                        &reviewer_name,
                        AgentRole::Reviewer,
                        &task,
                        started_ms,
                        duration,
                        (job.review_cost, 1),
                        reviewer_outcome,
                    );
                    let finding = ReviewFinding {
                        item_id: job.item.id(),
                        reviewer_agent: reviewer_name.clone(),
                        approved,
                        detail: detail.clone(),
                    };
                    let result = if approved {
                        Some(WorkResult {
                            item_id: job.item.id(),
                            producer_agent: job.producer_agent,
                            plots: job.plots,
                            attempts: job.attempts,
                            cost_units: job.item.cost_units(),
                            duration_ms: job.produce_duration_ms,
                        })
                    } else {
                        None
                    };
                    if reviewer_done
                        .send(ReviewOutcome {
                            finding,
                            log,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        drop(review_done_tx);

        if reviewer_spawn.is_err() {
            drop(job_senders);
            drop(job_receivers);
            drop(produce_tx);
            drop(review_tx);
            drop(produce_rx);
            drop(review_done_rx);
            return run_inline(
                config,
                items,
                executor,
                "single-fallback",
                "single-reviewer",
                true,
            );
        }

        // Spawn producer workers; each has a dedicated channel so agent ids stay known.
        let mut slots: Vec<WorkerSlot> = Vec::with_capacity(worker_count);
        let mut worker_spawn_failed = false;
        for (index, receiver) in job_receivers.into_iter().enumerate() {
            let Some(sender_slot) = job_senders.get(index) else {
                continue;
            };
            let worker_index = index;
            let agent_id = format!("producer-{}", index + 1);
            let thread_name = format!("ochart-{agent_id}");
            let worker_agent = agent_id.clone();
            let worker_tx = produce_tx.clone();
            let spawned = thread::Builder::new()
                .name(thread_name)
                .spawn_scoped(scope, move || {
                    while let Ok(assignment) = receiver.recv() {
                        let started = Instant::now();
                        let started_ms = elapsed_ms(started, assignment.swarm_start);
                        let result =
                            executor.produce(&assignment.item, &worker_agent, assignment.attempt);
                        let duration = since_ms(started);
                        if worker_tx
                            .send(ProduceOutcome {
                                worker_index,
                                item_index: assignment.item_index,
                                attempt: assignment.attempt,
                                agent_id: worker_agent.clone(),
                                result,
                                started_ms,
                                duration_ms: duration,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            if spawned.is_err() {
                worker_spawn_failed = true;
                break;
            }
            slots.push(WorkerSlot {
                agent_id,
                sender: sender_slot.clone(),
                busy: false,
                timed_out: None,
            });
        }
        drop(job_senders);
        drop(produce_tx);

        if worker_spawn_failed {
            drop(slots);
            drop(review_tx);
            drop(produce_rx);
            drop(review_done_rx);
            return run_inline(
                config,
                items,
                executor,
                "single-fallback",
                "single-reviewer",
                true,
            );
        }

        let mut bundle = OutputBundle::new();
        let mut to_start: VecDeque<usize> = items
            .iter()
            .enumerate()
            .filter(|(index, _)| admission.admitted[*index])
            .map(|(index, _)| index)
            .collect();
        let mut fallback_queue: VecDeque<usize> = VecDeque::new();
        let mut attempts = vec![0u32; items.len()];
        let mut in_flight: Vec<InFlight> = Vec::new();

        loop {
            // 1. Expire timed-out in-flight attempts.
            let now = Instant::now();
            let mut expired: Vec<InFlight> = Vec::new();
            in_flight.retain(|entry| {
                if entry.deadline <= now {
                    expired.push(InFlight {
                        worker_index: entry.worker_index,
                        item_index: entry.item_index,
                        attempt: entry.attempt,
                        sent_ms: entry.sent_ms,
                        deadline: entry.deadline,
                    });
                    false
                } else {
                    true
                }
            });
            for entry in expired {
                let item = &items[entry.item_index];
                let agent_id = slots
                    .get(entry.worker_index)
                    .map(|slot| slot.agent_id.clone())
                    .unwrap_or_else(|| "producer".to_owned());
                bundle.logs.push(make_log(
                    &agent_id,
                    AgentRole::Producer,
                    &task_label(item),
                    entry.sent_ms,
                    config.task_timeout_ms,
                    (item.cost_units(), entry.attempt),
                    "timeout".to_owned(),
                ));
                if let Some(slot) = slots.get_mut(entry.worker_index) {
                    slot.timed_out = Some((entry.item_index, entry.attempt));
                }
                schedule_after_failure(
                    entry.attempt,
                    max_attempts,
                    &mut to_start,
                    &mut fallback_queue,
                    entry.item_index,
                );
            }

            // 2. Dispatch to idle workers.
            while let Some(slot_index) = slots.iter().position(|slot| !slot.busy) {
                let Some(item_index) = to_start.pop_front() else {
                    break;
                };
                attempts[item_index] = attempts[item_index].saturating_add(1);
                let attempt = attempts[item_index];
                let item = items[item_index].clone();
                let agent_id = slots
                    .get(slot_index)
                    .map(|slot| slot.agent_id.clone())
                    .unwrap_or_default();
                let assignment = WorkerAssignment {
                    item_index,
                    item,
                    attempt,
                    swarm_start,
                };
                let sent = slots
                    .get(slot_index)
                    .is_some_and(|slot| slot.sender.send(assignment).is_ok());
                if sent {
                    let sent_ms = elapsed_ms(Instant::now(), swarm_start);
                    if let Some(slot) = slots.get_mut(slot_index) {
                        slot.busy = true;
                    }
                    in_flight.push(InFlight {
                        worker_index: slot_index,
                        item_index,
                        attempt,
                        sent_ms,
                        deadline: Instant::now() + timeout,
                    });
                } else {
                    let item = &items[item_index];
                    bundle.logs.push(make_log(
                        &agent_id,
                        AgentRole::Producer,
                        &task_label(item),
                        0,
                        0,
                        (item.cost_units(), attempt),
                        "error: worker channel closed".to_owned(),
                    ));
                    schedule_after_failure(
                        attempt,
                        max_attempts,
                        &mut to_start,
                        &mut fallback_queue,
                        item_index,
                    );
                }
            }

            if in_flight.is_empty() {
                if to_start.is_empty() {
                    break;
                }
                // No worker can take more work (all remaining workers are stuck on timed-out
                // attempts); hand the rest to the single-worker fallback.
                while let Some(item_index) = to_start.pop_front() {
                    fallback_queue.push_back(item_index);
                }
                break;
            }

            // 3. Wait for the next outcome or deadline.
            let wait = in_flight
                .iter()
                .map(|entry| entry.deadline.saturating_duration_since(Instant::now()))
                .min()
                .unwrap_or(timeout);
            match produce_rx.recv_timeout(wait) {
                Ok(outcome) => {
                    let slot_agent = slots
                        .get(outcome.worker_index)
                        .map(|slot| slot.agent_id.clone())
                        .unwrap_or_else(|| outcome.agent_id.clone());
                    if let Some(slot) = slots.get_mut(outcome.worker_index) {
                        slot.busy = false;
                        if slot.timed_out == Some((outcome.item_index, outcome.attempt)) {
                            slot.timed_out = None;
                            continue; // late result after timeout: already logged, slot freed
                        }
                    }
                    let position = in_flight.iter().position(|entry| {
                        entry.worker_index == outcome.worker_index
                            && entry.item_index == outcome.item_index
                            && entry.attempt == outcome.attempt
                    });
                    let Some(position) = position else {
                        continue;
                    };
                    in_flight.remove(position);
                    let item = &items[outcome.item_index];
                    let task = task_label(item);
                    match outcome.result {
                        Ok(plots) => {
                            bundle.logs.push(make_log(
                                &slot_agent,
                                AgentRole::Producer,
                                &task,
                                outcome.started_ms,
                                outcome.duration_ms,
                                (item.cost_units(), outcome.attempt),
                                "ok".to_owned(),
                            ));
                            if admission.reviewed[outcome.item_index] {
                                let review_cost = executor.review_cost(item);
                                let sent = review_tx
                                    .send(ReviewJob {
                                        item: item.clone(),
                                        plots,
                                        producer_agent: slot_agent.clone(),
                                        attempts: outcome.attempt,
                                        produce_duration_ms: outcome.duration_ms,
                                        review_cost,
                                    })
                                    .is_ok();
                                if !sent {
                                    bundle.errors.push(ItemFailure {
                                        item_id: item.id(),
                                        agent_id: slot_agent,
                                        detail: "reviewer channel closed".to_owned(),
                                    });
                                }
                            } else {
                                bundle.results.push(WorkResult {
                                    item_id: item.id(),
                                    producer_agent: slot_agent,
                                    plots,
                                    attempts: outcome.attempt,
                                    cost_units: item.cost_units(),
                                    duration_ms: outcome.duration_ms,
                                });
                            }
                        }
                        Err(detail) => {
                            bundle.logs.push(make_log(
                                &slot_agent,
                                AgentRole::Producer,
                                &task,
                                outcome.started_ms,
                                outcome.duration_ms,
                                (item.cost_units(), outcome.attempt),
                                format!("error: {detail}"),
                            ));
                            schedule_after_failure(
                                outcome.attempt,
                                max_attempts,
                                &mut to_start,
                                &mut fallback_queue,
                                outcome.item_index,
                            );
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // All workers exited unexpectedly: send everything remaining to fallback.
                    while let Some(item_index) = to_start.pop_front() {
                        fallback_queue.push_back(item_index);
                    }
                    in_flight.clear();
                    break;
                }
            }
        }

        // Workers are no longer needed; dropping their senders lets idle threads exit.
        drop(slots);

        // 4. Single-worker fallback for items whose worker attempts were exhausted.
        while let Some(item_index) = fallback_queue.pop_front() {
            let item = &items[item_index];
            attempts[item_index] = attempts[item_index].saturating_add(1);
            let attempt = attempts[item_index];
            bundle.fallback_used = true;
            let started = Instant::now();
            let started_ms = elapsed_ms(started, swarm_start);
            let result = executor.produce(item, "single-fallback", attempt);
            let duration = since_ms(started);
            let task = task_label(item);
            match result {
                Ok(plots) => {
                    bundle.logs.push(make_log(
                        "single-fallback",
                        AgentRole::Producer,
                        &task,
                        started_ms,
                        duration,
                        (item.cost_units(), attempt),
                        "ok".to_owned(),
                    ));
                    if admission.reviewed[item_index] {
                        let review_cost = executor.review_cost(item);
                        let sent = review_tx
                            .send(ReviewJob {
                                item: item.clone(),
                                plots,
                                producer_agent: "single-fallback".to_owned(),
                                attempts: attempt,
                                produce_duration_ms: duration,
                                review_cost,
                            })
                            .is_ok();
                        if !sent {
                            bundle.errors.push(ItemFailure {
                                item_id: item.id(),
                                agent_id: "single-fallback".to_owned(),
                                detail: "reviewer channel closed".to_owned(),
                            });
                        }
                    } else {
                        bundle.results.push(WorkResult {
                            item_id: item.id(),
                            producer_agent: "single-fallback".to_owned(),
                            plots,
                            attempts: attempt,
                            cost_units: item.cost_units(),
                            duration_ms: duration,
                        });
                    }
                }
                Err(detail) => {
                    bundle.logs.push(make_log(
                        "single-fallback",
                        AgentRole::Producer,
                        &task,
                        started_ms,
                        duration,
                        (item.cost_units(), attempt),
                        format!("error: {detail}"),
                    ));
                    bundle.errors.push(ItemFailure {
                        item_id: item.id(),
                        agent_id: "single-fallback".to_owned(),
                        detail,
                    });
                }
            }
        }

        // 5. Close the reviewer channel and collect its verdicts.
        drop(review_tx);
        for outcome in review_done_rx {
            bundle.logs.push(outcome.log);
            bundle.findings.push(outcome.finding);
            if let Some(result) = outcome.result {
                bundle.results.push(result);
            }
        }
        bundle.into_report(admission.skipped.clone())
    })
}
