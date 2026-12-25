//! Measured 10-study incremental step timing over 100k bars (M5 performance gate) and
//! forming-bar preview timing. Run with --nocapture (and --release for release numbers).

#![forbid(unsafe_code)]

mod support;

use std::time::Instant;

use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_indicators::{IndicatorRuntime, RuntimeConfig, StudyRequest, StudySummary};
use ochart_sdk::{InputValue, StudySettings};
use support::{Lcg, random_bar};

const BAR_COUNT: usize = 100_000;
const APPEND_STEPS: usize = 400;
const FORMING_STEPS: usize = 300;
const BUDGET_MS: f64 = 10.0;

fn series() -> SeriesKey {
    SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series")
}

fn studies() -> Vec<StudyRequest> {
    let catalog = ochart_indicators::BuiltinCatalog::new().expect("catalog");
    let defaults =
        |id: &str| StudySettings::from_defaults(catalog.get(id).expect("builtin").descriptor());
    vec![
        StudyRequest::new("sma", series(), defaults("sma")),
        StudyRequest::new("ema", series(), defaults("ema")),
        StudyRequest::new("vwap", series(), defaults("vwap")),
        StudyRequest::new("bollinger", series(), defaults("bollinger")),
        StudyRequest::new("rsi", series(), defaults("rsi")),
        StudyRequest::new("macd", series(), defaults("macd")),
        StudyRequest::new("atr", series(), defaults("atr")),
        StudyRequest::new("stochastic", series(), defaults("stochastic")),
        StudyRequest::new("volume", series(), defaults("volume")),
        StudyRequest::new(
            "rsi",
            series(),
            defaults("rsi").with_value("period", InputValue::Int(7)),
        ),
    ]
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((fraction * sorted.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[index]
}

fn report(label: &str, samples: &[f64], steps: usize) {
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite timing"));
    let total: f64 = sorted.iter().sum();
    let average = total / sorted.len().max(1) as f64;
    let p50 = percentile(&sorted, 0.50);
    let p95 = percentile(&sorted, 0.95);
    let p99 = percentile(&sorted, 0.99);
    let max = sorted.last().copied().unwrap_or(0.0);
    println!(
        "{label}: studies=10 bars={BAR_COUNT} steps={steps} total_ms={total:.3} avg_step_ms={average:.5}          p50_ms={p50:.5} p95_ms={p95:.5} p99_ms={p99:.5} max_ms={max:.5} build={}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}

fn synthetic_bars(count: usize) -> (usize, Vec<ClosedBar>, f64, i64) {
    let mut rng = Lcg::new(0x1234_5678_9ABC_DEF0);
    let mut bars = Vec::with_capacity(count + APPEND_STEPS + 4);
    let mut previous_close = 100.0;
    let mut time = 1_767_225_600_000 - 43_200_000;
    for index in 0..count {
        let bar = random_bar(&mut rng, time, previous_close, index % 41 == 7);
        previous_close = bar.close();
        time += 60_000;
        bars.push(bar);
    }
    (count, bars, previous_close, time)
}

fn append_bar(
    bars: &mut Vec<ClosedBar>,
    rng: &mut Lcg,
    previous_close: &mut f64,
    time: &mut i64,
) -> ClosedBar {
    let bar = random_bar(rng, *time, *previous_close, false);
    *previous_close = bar.close();
    *time += 60_000;
    bars.push(bar);
    bar
}

#[test]
fn ten_study_incremental_step_over_100k_bars_is_within_budget() {
    let (count, mut bars, mut previous_close, mut time) = synthetic_bars(BAR_COUNT);
    assert_eq!(bars.len(), count);
    let catalog = ochart_indicators::BuiltinCatalog::new().expect("catalog");
    let study_list = studies();
    assert_eq!(study_list.len(), 10);

    let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(16, 8)).expect("runtime");
    let build_start = Instant::now();
    for study in &study_list {
        let summary = runtime
            .apply(study, 1, &bars, None)
            .expect("initial full build");
        assert!(summary.recomputed());
        assert_eq!(summary.closed_bars(), BAR_COUNT);
    }
    let build_elapsed = build_start.elapsed();
    println!(
        "ten_study_full_build: bars={BAR_COUNT} studies=10 elapsed_ms={:.2} build={}",
        build_elapsed.as_secs_f64() * 1_000.0,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );

    // Sanity: the studies produce finite last values at the end of 100k bars.
    for study in &study_list {
        let output = runtime.output(study).expect("output");
        let definition = catalog.get(study.indicator_id()).expect("builtin");
        output
            .validate(definition.descriptor(), bars.len())
            .expect("valid output");
    }

    // Incremental closed-bar step: append one bar and apply all 10 studies.
    let mut rng = Lcg::new(0xFEED_FACE_CAFE_BEEF);
    let mut step_samples = Vec::with_capacity(APPEND_STEPS);
    let mut revision = 1u64;
    for _ in 0..APPEND_STEPS {
        let _ = append_bar(&mut bars, &mut rng, &mut previous_close, &mut time);
        revision += 1;
        let started = Instant::now();
        for study in &study_list {
            let summary: StudySummary = runtime
                .apply(study, revision, &bars, None)
                .expect("incremental apply");
            assert!(!summary.recomputed(), "step must be incremental");
            assert_eq!(summary.new_bars_applied(), 1);
        }
        step_samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    report("ten_study_incremental_step", &step_samples, APPEND_STEPS);
    let mut sorted = step_samples.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    let total: f64 = sorted.iter().sum();
    let average = total / sorted.len() as f64;
    let p95 = percentile(&sorted, 0.95);
    assert!(
        average <= BUDGET_MS && p95 <= BUDGET_MS,
        "10-study incremental step exceeded {BUDGET_MS} ms budget: avg {average}, p95 {p95}"
    );

    // Forming preview revisions without a new closed bar: 10 snapshots + preview update per step.
    let mut forming_samples = Vec::with_capacity(FORMING_STEPS);
    for step in 0..FORMING_STEPS {
        let change = ((step as f64) - 100.0) * 0.0001 * previous_close;
        let close = (previous_close + change).max(1.0);
        let forming = FormingBar::new(
            time,
            previous_close,
            close.max(previous_close) + 0.01,
            close.min(previous_close) - 0.01,
            close,
            1.5,
        )
        .expect("forming bar");
        let started = Instant::now();
        for study in &study_list {
            let summary = runtime
                .apply(study, revision, &bars, Some(&forming))
                .expect("forming preview apply");
            assert!(!summary.recomputed());
            assert_eq!(summary.new_bars_applied(), 0);
            assert!(summary.forming().is_some());
        }
        forming_samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    report(
        "ten_study_forming_revision_step",
        &forming_samples,
        FORMING_STEPS,
    );
    let mut sorted = forming_samples;
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    let forming_average: f64 = sorted.iter().sum::<f64>() / sorted.len() as f64;
    assert!(
        forming_average <= BUDGET_MS,
        "10-study forming revision exceeded {BUDGET_MS} ms budget: avg {forming_average}"
    );
}
