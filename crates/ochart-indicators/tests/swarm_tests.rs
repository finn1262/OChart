//! Compute swarm tests: orchestrator, reviewer independence, corruption rejection, retries,
//! timeouts, single-worker fallback, work budget, reviewer sampling and swarm-vs-single benchmark.

#![forbid(unsafe_code)]

mod support;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ochart_core::{ClosedBar, SeriesKey, Timeframe};
use ochart_indicators::{
    AgentRole, ComputeSwarm, StudyExecutor, StudyRequest, StudyTask, SwarmConfig, SwarmExecutor,
    WorkItem, plots_agree,
};
use ochart_sdk::{InputValue, PlotSeries, StudySettings};
use support::{Lcg, random_bar};

const START_TIME: i64 = 1_767_225_600_000;

fn series() -> SeriesKey {
    SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series")
}

fn bars(count: usize, seed: u64) -> Arc<Vec<ClosedBar>> {
    let mut rng = Lcg::new(seed);
    let mut bars = Vec::with_capacity(count);
    let mut previous_close = 100.0;
    let mut time = START_TIME;
    for index in 0..count {
        let bar = random_bar(&mut rng, time, previous_close, index % 37 == 0);
        previous_close = bar.close();
        time += 60_000;
        bars.push(bar);
    }
    Arc::new(bars)
}

fn request(id: &str, overrides: &[(&str, i64)]) -> StudyRequest {
    let catalog = ochart_indicators::BuiltinCatalog::new().expect("catalog");
    let descriptor = catalog.get(id).expect("builtin").descriptor();
    let mut settings = StudySettings::from_defaults(descriptor);
    for (key, value) in overrides {
        settings = settings.with_value(*key, InputValue::Int(*value));
    }
    StudyRequest::new(id, series(), settings)
}

fn item(id: u64, request: StudyRequest, bars: &Arc<Vec<ClosedBar>>, revision: u64) -> WorkItem {
    WorkItem::new(id, StudyTask::new(request, revision, Arc::clone(bars)))
}

fn test_swarm(config: SwarmConfig) -> ComputeSwarm {
    ComputeSwarm::new(config).expect("swarm")
}

#[test]
fn swarm_config_rejects_zero_workers_or_timeout() {
    assert!(ComputeSwarm::new(SwarmConfig::default().with_max_workers(0)).is_err());
    assert!(ComputeSwarm::new(SwarmConfig::default().with_task_timeout_ms(0)).is_err());
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_max_retries(0),
    );
    assert_eq!(swarm.config().max_workers(), 2);
    assert_eq!(swarm.config().max_retries(), 0);
}

#[test]
fn swarm_computes_independent_studies_and_reviews_every_result() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_work_budget_units(10_000)
            .with_task_timeout_ms(10_000)
            .with_max_retries(1)
            .with_reviewer_sample(1),
    );
    let shared = bars(150, 11);
    let tasks = vec![
        StudyTask::new(request("sma", &[]), 5, Arc::clone(&shared)),
        StudyTask::new(request("ema", &[]), 5, Arc::clone(&shared)),
        StudyTask::new(request("rsi", &[("period", 7)]), 5, Arc::clone(&shared)),
    ];
    let report = swarm.run_studies(tasks);
    assert_eq!(report.results().len(), 3);
    assert_eq!(report.review_findings().len(), 3);
    assert!(report.errors().is_empty());
    assert!(!report.fallback_to_single());
    assert!(report.skipped_items().is_empty());
    for (index, result) in report.results().iter().enumerate() {
        assert_eq!(result.item_id(), index as u64);
        assert!(result.producer_agent().starts_with("producer-"));
        assert_eq!(result.attempts(), 1);
        assert_eq!(result.cost_units(), 1); // 150 bars -> one started work unit
        assert_eq!(result.plots().len(), 1);
    }
    for finding in report.review_findings() {
        assert!(finding.approved(), "finding rejected: {}", finding.detail());
        assert_eq!(finding.reviewer_agent(), "reviewer-1");
        assert_eq!(finding.detail(), "approved");
    }
    let producer_logs = report
        .logs()
        .iter()
        .filter(|log| log.role() == AgentRole::Producer)
        .count();
    let reviewer_logs = report
        .logs()
        .iter()
        .filter(|log| log.role() == AgentRole::Reviewer)
        .count();
    assert_eq!(producer_logs, 3);
    assert_eq!(reviewer_logs, 3);
    assert_eq!(report.total_cost_units(), 6);
    for log in report.logs() {
        assert!(!log.task().is_empty());
        assert!(!log.agent_id().is_empty());
        assert_eq!(log.attempts(), 1);
        assert!(log.cost_units() >= 1);
        if log.role() == AgentRole::Producer {
            assert!(
                log.outcome() == "ok",
                "unexpected producer outcome {}",
                log.outcome()
            );
            assert!(log.agent_id().starts_with("producer-"));
        } else {
            assert_eq!(log.outcome(), "approved");
        }
    }
}

struct CorruptingExecutor {
    inner: StudyExecutor,
}

impl SwarmExecutor for CorruptingExecutor {
    fn produce(
        &self,
        item: &WorkItem,
        agent_id: &str,
        attempt: u32,
    ) -> Result<Vec<PlotSeries>, String> {
        let mut plots = self.inner.produce(item, agent_id, attempt)?;
        if let Some(first) = plots.first_mut() {
            let mut values = first.values().to_vec();
            if let Some(last_finite) = values.iter_mut().rev().find(|value| value.is_finite()) {
                *last_finite += 1.0;
            }
            let plot_id = first.plot_id().to_owned();
            let corrupted = PlotSeries::new(plot_id, values);
            if let Some(slot) = plots.first_mut() {
                *slot = corrupted;
            }
        }
        Ok(plots)
    }

    fn review(&self, item: &WorkItem, plots: &[PlotSeries]) -> Result<(), String> {
        self.inner.review(item, plots)
    }
}

#[test]
fn reviewer_rejects_deliberately_corrupted_result() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(1)
            .with_max_retries(0)
            .with_task_timeout_ms(10_000),
    );
    let executor = CorruptingExecutor {
        inner: StudyExecutor::new().expect("executor"),
    };
    let shared = bars(120, 21);
    let items = vec![item(0, request("sma", &[]), &shared, 1)];
    let report = swarm.run_with_executor(items, &executor);
    assert!(
        report.results().is_empty(),
        "corrupted result must not be accepted"
    );
    assert_eq!(report.review_findings().len(), 1);
    let finding = &report.review_findings()[0];
    assert!(!finding.approved());
    assert_eq!(finding.item_id(), 0);
    assert_eq!(finding.reviewer_agent(), "reviewer-1");
    assert!(
        finding.detail().contains("mismatch"),
        "unexpected detail: {}",
        finding.detail()
    );
    assert!(report.errors().is_empty());
    assert!(!report.fallback_to_single());
    let reviewer = report
        .logs()
        .iter()
        .find(|log| log.role() == AgentRole::Reviewer)
        .expect("reviewer log");
    assert!(reviewer.outcome().starts_with("rejected:"));
    let producer = report
        .logs()
        .iter()
        .find(|log| log.role() == AgentRole::Producer)
        .expect("producer log");
    assert_eq!(producer.outcome(), "ok");
}

struct WorkerFailingExecutor {
    inner: StudyExecutor,
}

impl SwarmExecutor for WorkerFailingExecutor {
    fn produce(
        &self,
        item: &WorkItem,
        agent_id: &str,
        attempt: u32,
    ) -> Result<Vec<PlotSeries>, String> {
        if agent_id == "single-fallback" {
            self.inner.produce(item, agent_id, attempt)
        } else {
            Err("simulated worker failure".to_owned())
        }
    }

    fn review(&self, item: &WorkItem, plots: &[PlotSeries]) -> Result<(), String> {
        self.inner.review(item, plots)
    }
}

#[test]
fn worker_failures_retry_then_fall_back_to_single_worker() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_max_retries(1)
            .with_task_timeout_ms(10_000),
    );
    let executor = WorkerFailingExecutor {
        inner: StudyExecutor::new().expect("executor"),
    };
    let shared = bars(100, 31);
    let items = vec![
        item(0, request("sma", &[]), &shared, 1),
        item(1, request("ema", &[]), &shared, 1),
    ];
    let report = swarm.run_with_executor(items, &executor);
    assert_eq!(report.results().len(), 2);
    assert_eq!(report.review_findings().len(), 2);
    assert!(
        report
            .review_findings()
            .iter()
            .all(|finding| finding.approved())
    );
    assert!(report.errors().is_empty());
    assert!(report.fallback_to_single());
    for result in report.results() {
        assert_eq!(result.producer_agent(), "single-fallback");
        // Two worker attempts plus the fallback attempt.
        assert_eq!(result.attempts(), 3);
    }
    let worker_errors = report
        .logs()
        .iter()
        .filter(|log| log.role() == AgentRole::Producer && log.agent_id().starts_with("producer-"))
        .count();
    let fallback_ok = report
        .logs()
        .iter()
        .filter(|log| log.agent_id() == "single-fallback" && log.outcome() == "ok")
        .count();
    assert_eq!(worker_errors, 4);
    assert_eq!(fallback_ok, 2);
    // 4 failed worker attempts + 2 fallback successes + 2 reviews = 8 units.
    assert_eq!(report.total_cost_units(), 8);
    assert!(
        report
            .logs()
            .iter()
            .filter(|log| log.agent_id().starts_with("producer-"))
            .all(|log| log.outcome().starts_with("error:"))
    );
}

/// Gate that blocks the deliberately slow attempt until the retry attempt starts.
struct RetryGate {
    released: Mutex<bool>,
    condvar: Condvar,
}

impl RetryGate {
    fn new() -> Self {
        Self {
            released: Mutex::new(false),
            condvar: Condvar::new(),
        }
    }

    /// Waits until [`Self::release`] is called, re-checking the predicate after every wakeup
    /// (`wait_timeout` may return spuriously). The safety timeout only unblocks a failed test.
    fn wait(&self, safety: Duration) -> bool {
        let deadline = Instant::now() + safety;
        let mut released = self.released.lock().expect("gate lock");
        while !*released {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, _) = self
                .condvar
                .wait_timeout(released, deadline - now)
                .expect("gate wait");
            released = guard;
        }
        true
    }

    fn release(&self) {
        let mut released = self.released.lock().expect("gate lock");
        *released = true;
        self.condvar.notify_all();
    }

    fn is_released(&self) -> bool {
        *self.released.lock().expect("gate lock")
    }
}

/// Deterministic timeout executor for a single-item run with `max_workers = 2`:
/// producer-1 takes the only item and blocks in its first attempt on the condition variable;
/// producer-2 stays idle. When the orchestrator deadline expires it logs the timeout and must
/// dispatch the retry (attempt 2) to the idle producer-2 by construction. The retry releases the
/// gate at entry, before computing, so the blocked attempt never depends on the retry finishing
/// inside the deadline, on the size of the study, or on fallback.
struct GatedSlowExecutor {
    inner: StudyExecutor,
    gate: Arc<RetryGate>,
}

impl SwarmExecutor for GatedSlowExecutor {
    fn produce(
        &self,
        item: &WorkItem,
        agent_id: &str,
        attempt: u32,
    ) -> Result<Vec<PlotSeries>, String> {
        if agent_id == "producer-2" && attempt >= 2 {
            self.gate.release();
        }
        if agent_id == "producer-1" && attempt == 1 && !self.gate.wait(Duration::from_secs(10)) {
            return Err("retry gate safety timeout".to_owned());
        }
        self.inner.produce(item, agent_id, attempt)
    }

    fn review(&self, item: &WorkItem, plots: &[PlotSeries]) -> Result<(), String> {
        self.inner.review(item, plots)
    }
}

#[test]
fn timed_out_attempt_is_retried_on_another_worker() {
    const TIMEOUT_MS: u64 = 1_000;
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_max_retries(1)
            .with_task_timeout_ms(TIMEOUT_MS),
    );
    let gate = Arc::new(RetryGate::new());
    let executor = GatedSlowExecutor {
        inner: StudyExecutor::new().expect("executor"),
        gate: Arc::clone(&gate),
    };
    // A single tiny study: only producer-1 takes it, so producer-2 is guaranteed idle when the
    // first attempt times out and the retry always runs as producer-2 attempt 2.
    let shared = bars(60, 41);
    let items = vec![item(0, request("sma", &[("period", 5)]), &shared, 2)];
    let report = swarm.run_with_executor(items, &executor);
    assert!(
        gate.is_released(),
        "retry attempt must have released the blocked slow attempt"
    );
    assert_eq!(report.results().len(), 1);
    assert!(!report.fallback_to_single());
    assert!(report.errors().is_empty());
    assert!(report.skipped_items().is_empty());
    let result = &report.results()[0];
    assert_eq!(result.item_id(), 0);
    assert_eq!(result.attempts(), 2);
    assert_eq!(result.producer_agent(), "producer-2");
    assert!(
        report
            .review_findings()
            .iter()
            .all(|finding| finding.approved())
    );
    assert_eq!(report.review_findings().len(), 1);

    let producer_logs: Vec<_> = report
        .logs()
        .iter()
        .filter(|log| log.role() == AgentRole::Producer)
        .collect();
    // Exactly two producer log entries: the timeout of attempt 1 and the successful retry
    // (attempt 2). The late result of the blocked producer-1 attempt is ignored.
    assert_eq!(producer_logs.len(), 2, "producer logs: {producer_logs:?}");
    let timeout_logs: Vec<_> = producer_logs
        .iter()
        .filter(|log| log.outcome() == "timeout")
        .copied()
        .collect();
    assert_eq!(timeout_logs.len(), 1, "expected exactly one timeout log");
    assert_eq!(timeout_logs[0].agent_id(), "producer-1");
    assert_eq!(timeout_logs[0].attempts(), 1);
    assert_eq!(timeout_logs[0].duration_ms(), TIMEOUT_MS);
    let ok_logs: Vec<_> = producer_logs
        .iter()
        .filter(|log| log.outcome() == "ok")
        .copied()
        .collect();
    assert_eq!(ok_logs.len(), 1, "expected exactly one ok producer log");
    assert_eq!(ok_logs[0].agent_id(), "producer-2");
    assert_eq!(ok_logs[0].attempts(), 2);
    assert_eq!(ok_logs[0].cost_units(), 1);
    // One timeout attempt + one retry attempt + one review = 3 work units.
    assert_eq!(report.total_cost_units(), 3);
}

#[test]
fn work_budget_skips_items_that_do_not_fit() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_max_retries(0)
            .with_task_timeout_ms(10_000)
            .with_work_budget_units(40),
    );
    // 10_000 bars -> 10 work units. Reservation per item: 10 * (0 retries + first + fallback) + 10 review = 30.
    let shared = bars(10_000, 51);
    assert_eq!(
        StudyTask::new(request("sma", &[]), 1, Arc::clone(&shared)).cost_units(),
        10
    );
    let items = vec![
        item(0, request("sma", &[]), &shared, 1),
        item(1, request("ema", &[]), &shared, 1),
        item(2, request("rsi", &[]), &shared, 1),
    ];
    let report = swarm.run(items);
    assert_eq!(report.results().len(), 1);
    assert_eq!(report.results()[0].item_id(), 0);
    assert_eq!(report.skipped_items(), &[1, 2]);
    assert_eq!(report.total_cost_units(), 20);
    assert!(report.total_cost_units() <= 40);
    assert_eq!(report.review_findings().len(), 1);
}

#[test]
fn reviewer_sample_limits_review_frequency() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_reviewer_sample(2)
            .with_max_retries(0),
    );
    let shared = bars(90, 61);
    let items = vec![
        item(0, request("sma", &[]), &shared, 1),
        item(1, request("ema", &[]), &shared, 1),
        item(2, request("atr", &[]), &shared, 1),
    ];
    let report = swarm.run(items);
    assert_eq!(report.results().len(), 3);
    // Positions 0 and 2 are reviewed, position 1 is not sampled.
    assert_eq!(report.review_findings().len(), 2);
    let reviewed_ids: Vec<u64> = report
        .review_findings()
        .iter()
        .map(|finding| finding.item_id())
        .collect();
    assert_eq!(reviewed_ids, vec![0, 2]);
    assert!(
        report
            .review_findings()
            .iter()
            .all(|finding| finding.approved())
    );
    // 3 producer units + 2 review units.
    assert_eq!(report.total_cost_units(), 5);
}

#[test]
fn single_baseline_matches_swarm_and_logs_single_agents() {
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(2)
            .with_max_retries(0)
            .with_task_timeout_ms(10_000),
    );
    let shared = bars(110, 71);
    let items = vec![
        item(0, request("sma", &[]), &shared, 1),
        item(1, request("macd", &[]), &shared, 1),
    ];
    let parallel = swarm.run(items.clone());
    let single = swarm.run_single(&items);
    assert_eq!(single.results().len(), 2);
    assert_eq!(single.review_findings().len(), 2);
    assert!(!single.fallback_to_single());
    for (left, right) in parallel.results().iter().zip(single.results()) {
        assert_eq!(left.item_id(), right.item_id());
        plots_agree(left.plots(), right.plots(), 1e-12).expect("parallel equals single");
    }
    for log in single.logs() {
        assert!(log.agent_id() == "single-producer" || log.agent_id() == "single-reviewer");
    }
    assert_eq!(single.total_cost_units(), parallel.total_cost_units());
}

#[test]
fn swarm_vs_single_benchmark_ten_studies_100k_bars() {
    const STUDIES: usize = 10;
    const BAR_COUNT: usize = 100_000;
    let available = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(4);
    let workers = available.clamp(2, 6);
    let swarm = test_swarm(
        SwarmConfig::default()
            .with_max_workers(workers)
            .with_max_retries(1)
            .with_task_timeout_ms(60_000)
            .with_work_budget_units(100_000),
    );
    let shared = bars(BAR_COUNT, 0xBEEF);
    let requests = vec![
        request("sma", &[]),
        request("ema", &[]),
        request("vwap", &[]),
        request("bollinger", &[]),
        request("rsi", &[]),
        request("macd", &[]),
        request("atr", &[]),
        request("stochastic", &[]),
        request("volume", &[]),
        request("rsi", &[("period", 7)]),
    ];
    assert_eq!(requests.len(), STUDIES);
    let items: Vec<WorkItem> = requests
        .into_iter()
        .enumerate()
        .map(|(index, study)| item(index as u64, study, &shared, 9))
        .collect();

    let swarm_start = Instant::now();
    let swarm_report = swarm.run(items.clone());
    let swarm_elapsed = swarm_start.elapsed();

    let single_start = Instant::now();
    let single_report = swarm.run_single(&items);
    let single_elapsed = single_start.elapsed();

    assert_eq!(swarm_report.results().len(), STUDIES);
    assert_eq!(swarm_report.review_findings().len(), STUDIES);
    assert!(swarm_report.errors().is_empty());
    assert!(!swarm_report.fallback_to_single());
    assert_eq!(single_report.results().len(), STUDIES);
    assert!(
        single_report
            .review_findings()
            .iter()
            .all(|finding| finding.approved())
    );
    for (parallel_result, single_result) in
        swarm_report.results().iter().zip(single_report.results())
    {
        assert_eq!(parallel_result.item_id(), single_result.item_id());
        plots_agree(parallel_result.plots(), single_result.plots(), 1e-12)
            .expect("swarm and single results must agree");
    }

    let swarm_ms = swarm_elapsed.as_secs_f64() * 1_000.0;
    let single_ms = single_elapsed.as_secs_f64() * 1_000.0;
    let speedup = if swarm_ms > 0.0 {
        single_ms / swarm_ms
    } else {
        0.0
    };
    let cpu = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown".to_owned());
    println!(
        "swarm_vs_single_benchmark: studies={STUDIES} bars={BAR_COUNT} workers={workers} available_parallelism={available}          max_retries={} reviewer_sample={} cost_units_swarm={} cost_units_single={} cpu={cpu} build={}",
        swarm.config().max_retries(),
        swarm.config().reviewer_sample(),
        swarm_report.total_cost_units(),
        single_report.total_cost_units(),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
    );
    println!(
        "swarm_vs_single_timing: swarm_ms={swarm_ms:.2} single_ms={single_ms:.2} speedup={speedup:.2}x"
    );
    assert_eq!(
        swarm_report.total_cost_units(),
        single_report.total_cost_units(),
        "same work and review policy must cost the same"
    );
    // 10 studies of 100k bars cost 100 units each for production and review.
    assert_eq!(swarm_report.total_cost_units(), 10 * 100 * 2);
}

#[test]
fn benchmark_rejects_bad_plots_quickly() {
    // Guard for the reviewer comparison helper used by the benchmark: a NaN position change,
    // length change, missing plot or tolerance escape must all be rejected.
    let expected = vec![
        PlotSeries::new("a", vec![f64::NAN, 1.0, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    let identical = expected.clone();
    assert!(plots_agree(&expected, &identical, 1e-9).is_ok());
    let shifted_nan = vec![
        PlotSeries::new("a", vec![1.0, f64::NAN, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &shifted_nan, 1e-9).is_err());
    let close = vec![
        PlotSeries::new("a", vec![f64::NAN, 1.0 + 1e-12, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &close, 1e-9).is_ok());
    let far = vec![
        PlotSeries::new("a", vec![f64::NAN, 1.0 + 1e-3, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &far, 1e-9).is_err());
    let short = vec![
        PlotSeries::new("a", vec![f64::NAN, 1.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &short, 1e-9).is_err());
    let renamed = vec![
        PlotSeries::new("x", vec![f64::NAN, 1.0, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &renamed, 1e-9).is_err());
    let infinite = vec![
        PlotSeries::new("a", vec![f64::INFINITY, 1.0, 2.0]),
        PlotSeries::new("b", vec![0.0, 0.5]),
    ];
    assert!(plots_agree(&expected, &infinite, 1e-9).is_err());
}

#[test]
fn study_executor_produce_and_review_agree_for_every_builtin() {
    let executor = StudyExecutor::new().expect("executor");
    let shared = bars(200, 81);
    let catalog = ochart_indicators::BuiltinCatalog::new().expect("catalog");
    for id in catalog.ids() {
        let study = request(id, &[]);
        let work = item(0, study, &shared, 1);
        let plots = executor.produce(&work, "producer-1", 1).expect("produce");
        let descriptor = catalog.get(id).expect("builtin").descriptor();
        assert_eq!(plots.len(), descriptor.plots().len());
        assert!(executor.review(&work, &plots).is_ok(), "{id} review failed");
    }
}
