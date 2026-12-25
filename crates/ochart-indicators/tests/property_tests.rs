//! Deterministic property tests: incremental vs batch parity and runtime parity across random
//! sequences of new bars, forming revisions, gaps and refetch replacements.

#![forbid(unsafe_code)]

mod support;

use std::sync::Arc;

use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_indicators::{
    BuiltinCatalog, IndicatorRuntime, RuntimeConfig, StudyRequest, create_incremental_study,
};
use ochart_sdk::{InputValue, StudySettings};
use support::{Lcg, assert_close, assert_outputs_close, assert_series_close, random_bar};

const PARITY_TOLERANCE: f64 = 1e-9;
const START_TIME: i64 = 1_767_225_600_000 - 20 * 60_000; // 23:40 UTC

fn series() -> SeriesKey {
    SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("series")
}

fn catalog() -> BuiltinCatalog {
    BuiltinCatalog::new().expect("catalog")
}

/// One study configuration to exercise.
struct StudyCase {
    indicator: &'static str,
    settings: StudySettings,
}

fn study_cases(catalog: &BuiltinCatalog) -> Vec<StudyCase> {
    let defaults =
        |id: &str| StudySettings::from_defaults(catalog.get(id).expect("builtin").descriptor());
    let with = |id: &str, key: &str, value: InputValue| defaults(id).with_value(key, value);
    vec![
        StudyCase {
            indicator: "sma",
            settings: defaults("sma"),
        },
        StudyCase {
            indicator: "sma",
            settings: with("sma", "period", InputValue::Int(5)),
        },
        StudyCase {
            indicator: "ema",
            settings: defaults("ema"),
        },
        StudyCase {
            indicator: "ema",
            settings: with("ema", "period", InputValue::Int(7)),
        },
        StudyCase {
            indicator: "vwap",
            settings: defaults("vwap"),
        },
        StudyCase {
            indicator: "vwap",
            settings: with(
                "vwap",
                "anchor",
                InputValue::Choice("continuous".to_owned()),
            ),
        },
        StudyCase {
            indicator: "bollinger",
            settings: defaults("bollinger"),
        },
        StudyCase {
            indicator: "bollinger",
            settings: defaults("bollinger")
                .with_value("period", InputValue::Int(10))
                .with_value("multiplier", InputValue::Float(1.5)),
        },
        StudyCase {
            indicator: "rsi",
            settings: defaults("rsi"),
        },
        StudyCase {
            indicator: "rsi",
            settings: with("rsi", "period", InputValue::Int(6)),
        },
        StudyCase {
            indicator: "macd",
            settings: defaults("macd"),
        },
        StudyCase {
            indicator: "macd",
            settings: defaults("macd")
                .with_value("fast_period", InputValue::Int(5))
                .with_value("slow_period", InputValue::Int(13))
                .with_value("signal_period", InputValue::Int(4)),
        },
        StudyCase {
            indicator: "atr",
            settings: defaults("atr"),
        },
        StudyCase {
            indicator: "atr",
            settings: with("atr", "period", InputValue::Int(6)),
        },
        StudyCase {
            indicator: "stochastic",
            settings: defaults("stochastic"),
        },
        StudyCase {
            indicator: "stochastic",
            settings: defaults("stochastic")
                .with_value("k_period", InputValue::Int(7))
                .with_value("k_smooth", InputValue::Int(2))
                .with_value("d_period", InputValue::Int(4)),
        },
        StudyCase {
            indicator: "volume",
            settings: defaults("volume"),
        },
        StudyCase {
            indicator: "volume",
            settings: with("volume", "ma_period", InputValue::Int(5)),
        },
    ]
}

fn make_forming(rng: &mut Lcg, time: i64, previous_close: f64) -> FormingBar {
    let open = previous_close;
    let change = (rng.next_f64() - 0.5) * 0.02 * previous_close;
    let close = (open + change).max(1.0);
    let spread = 0.004 * previous_close;
    let high = open.max(close) + rng.next_f64() * spread;
    let low = (open.min(close) - rng.next_f64() * spread).max(0.5);
    let volume = if rng.range_usize(19) == 0 {
        0.0
    } else {
        (rng.next_f64() * 500.0).round() / 10_000.0 + 0.0001
    };
    FormingBar::new(time, open, high, low, close, volume).expect("valid forming bar")
}

fn forming_as_closed(forming: &FormingBar) -> ClosedBar {
    ClosedBar::new(
        forming.time(),
        forming.open(),
        forming.high(),
        forming.low(),
        forming.close(),
        forming.volume(),
    )
    .expect("forming bar is a valid closed bar")
}

fn batch(
    catalog: &BuiltinCatalog,
    case: &StudyCase,
    bars: &[ClosedBar],
) -> ochart_sdk::IndicatorOutput {
    catalog
        .get(case.indicator)
        .expect("builtin")
        .compute(bars, &case.settings)
        .expect("batch compute")
}

fn verify_closed(
    runtime: &IndicatorRuntime,
    request: &StudyRequest,
    catalog: &BuiltinCatalog,
    case: &StudyCase,
    bars: &[ClosedBar],
    context: &str,
) {
    let expected = batch(catalog, case, bars);
    expected
        .validate(
            catalog.get(case.indicator).expect("builtin").descriptor(),
            bars.len(),
        )
        .expect("batch output validates");
    let actual = runtime.output(request).expect("cached output");
    assert_outputs_close(&expected, &actual, PARITY_TOLERANCE, context)
        .unwrap_or_else(|error| panic!("{context}: {error}"));
}

fn verify_forming(
    runtime: &IndicatorRuntime,
    request: &StudyRequest,
    case: &StudyCase,
    bars: &[ClosedBar],
    forming: Option<&FormingBar>,
    summary: &ochart_indicators::StudySummary,
    context: &str,
) {
    let definition = runtime.catalog().get(case.indicator).expect("builtin");
    let descriptor = definition.descriptor();
    match forming {
        None => {
            assert!(
                summary.forming().is_none(),
                "{context}: expected no forming values"
            );
            assert!(runtime.forming_values(request).is_none());
        }
        Some(forming_bar) => {
            let mut extended = bars.to_vec();
            extended.push(forming_as_closed(forming_bar));
            let provisional = definition
                .compute(&extended, &case.settings)
                .expect("provisional compute");
            let summary_forming = summary.forming().expect("summary forming values");
            assert_eq!(summary_forming.len(), descriptor.plots().len());
            for (plot_index, plot) in provisional.plots().iter().enumerate() {
                let expected = plot.values().last().copied().unwrap_or(f64::NAN);
                let actual = summary_forming[plot_index];
                assert_close(
                    expected,
                    actual,
                    PARITY_TOLERANCE,
                    &format!("{context}.forming.{}", plot.plot_id()),
                )
                .unwrap_or_else(|error| panic!("{error}"));
                let cached = runtime.forming_values(request).expect("cached forming");
                assert_eq!(cached[plot_index].to_bits(), actual.to_bits());
            }
        }
    }
}

#[test]
fn incremental_state_matches_batch_for_random_series() {
    let catalog = catalog();
    for (case_index, case) in study_cases(&catalog).iter().enumerate() {
        let definition = catalog.get(case.indicator).expect("builtin");
        let descriptor = definition.descriptor();
        let mut rng = Lcg::new(0xC0FFEE_u64 + case_index as u64 * 97);
        let mut bars = Vec::new();
        let mut previous_close = 100.0;
        let mut time = START_TIME;
        for index in 0..140 {
            let bar = random_bar(&mut rng, time, previous_close, index % 31 == 3);
            previous_close = bar.close();
            time += if index % 41 == 17 { 3_600_000 } else { 60_000 };
            bars.push(bar);
        }
        let expected = definition.compute(&bars, &case.settings).expect("batch");
        expected.validate(descriptor, bars.len()).expect("valid");

        let mut state = create_incremental_study(case.indicator, &case.settings).expect("state");
        let plot_count = descriptor.plots().len();
        let mut streamed: Vec<Vec<f64>> = vec![Vec::new(); plot_count];
        let mut scratch = vec![f64::NAN; plot_count];
        for bar in &bars {
            state.update(bar);
            state.write_values(&mut scratch);
            for (series, value) in streamed.iter_mut().zip(scratch.iter()) {
                series.push(*value);
            }
        }
        for (plot, values) in expected.plots().iter().zip(streamed.iter()) {
            assert_series_close(
                plot.values(),
                values,
                PARITY_TOLERANCE,
                &format!("stream {}.{}", case.indicator, plot.plot_id()),
            )
            .unwrap_or_else(|error| panic!("{error}"));
        }

        // reset + replay is deterministic and snapshot copies are independent.
        state.reset();
        let copy = state.snapshot();
        let mut replayed: Vec<Vec<f64>> = vec![Vec::new(); plot_count];
        for bar in &bars {
            state.update(bar);
            state.write_values(&mut scratch);
            for (series, value) in replayed.iter_mut().zip(scratch.iter()) {
                series.push(*value);
            }
        }
        for (left, right) in streamed.iter().zip(replayed.iter()) {
            assert_series_close(left, right, 0.0, "replay").expect("replay matches first run");
        }
        // The snapshot was taken before replay, so it still matches a fresh initial state.
        let fresh = create_incremental_study(case.indicator, &case.settings).expect("state");
        let mut initial = vec![f64::NAN; plot_count];
        let mut copied = vec![f64::NAN; plot_count];
        fresh.write_values(&mut initial);
        copy.write_values(&mut copied);
        assert_series_close(&initial, &copied, 0.0, "snapshot initial state")
            .expect("copy matches fresh state");
    }
}

struct SimState {
    rng: Lcg,
    bars: Vec<ClosedBar>,
    revision: u64,
    previous_close: f64,
    time: i64,
}

impl SimState {
    fn new(seed: u64) -> Self {
        let mut rng = Lcg::new(seed);
        let mut bars = Vec::new();
        let mut previous_close = 100.0;
        let mut time = START_TIME;
        for index in 0..40 {
            let bar = random_bar(&mut rng, time, previous_close, index % 23 == 5);
            previous_close = bar.close();
            time = bar.time() + 60_000;
            bars.push(bar);
        }
        Self {
            rng,
            bars,
            revision: 1,
            previous_close,
            time,
        }
    }

    fn append_bar(&mut self, time_gap_ms: i64) {
        let bar = random_bar(&mut self.rng, self.time, self.previous_close, false);
        self.previous_close = bar.close();
        self.time = bar.time() + time_gap_ms;
        self.bars.push(bar);
        self.revision += 1;
    }

    fn next_forming(&mut self) -> FormingBar {
        make_forming(&mut self.rng, self.time, self.previous_close)
    }
}

#[test]
fn runtime_parity_across_append_forming_gap_and_refetch_sequences() {
    let catalog = catalog();
    let request_series = series();
    for (case_index, case) in study_cases(&catalog).iter().enumerate() {
        for seed in 0..2u64 {
            let seed_value = 0x5EED_u64 + case_index as u64 * 1009 + seed * 7919;
            let mut sim = SimState::new(seed_value);
            let request = StudyRequest::new(
                case.indicator,
                request_series.clone(),
                case.settings.clone(),
            );
            let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(2, 4)).expect("runtime");
            let definition = catalog.get(case.indicator).expect("builtin");
            let context = format!("{} seed {seed}", case.indicator);

            // Initial full build.
            let initial = runtime
                .apply(&request, sim.revision, &sim.bars, None)
                .expect("initial apply");
            assert!(
                initial.recomputed(),
                "{context}: initial apply must recompute"
            );
            verify_closed(&runtime, &request, &catalog, case, &sim.bars, &context);

            let mut forming: Option<FormingBar> = None;
            for step in 0..44 {
                let step_context = format!("{context} step {step}");
                let operation = sim.rng.range_usize(6);
                match operation {
                    0 | 1 => {
                        // Append one or two closed bars; revision bumps by the appended count.
                        let count = 1 + sim.rng.range_usize(2);
                        for _ in 0..count {
                            sim.append_bar(60_000);
                        }
                        if sim.rng.range_usize(4) != 0 {
                            forming = Some(sim.next_forming());
                        }
                        let summary = runtime
                            .apply(&request, sim.revision, &sim.bars, forming.as_ref())
                            .expect("append apply");
                        assert!(
                            !summary.recomputed(),
                            "{step_context}: append should be incremental"
                        );
                        assert_eq!(summary.new_bars_applied(), count, "{step_context}");
                        verify_closed(&runtime, &request, &catalog, case, &sim.bars, &step_context);
                        verify_forming(
                            &runtime,
                            &request,
                            case,
                            &sim.bars,
                            forming.as_ref(),
                            &summary,
                            &step_context,
                        );
                    }
                    2 => {
                        // Forming revision without a new closed bar.
                        forming = if sim.rng.range_usize(4) == 0 {
                            None
                        } else {
                            Some(sim.next_forming())
                        };
                        let summary = runtime
                            .apply(&request, sim.revision, &sim.bars, forming.as_ref())
                            .expect("forming revision apply");
                        assert!(
                            !summary.recomputed(),
                            "{step_context}: forming must not recompute"
                        );
                        assert_eq!(summary.new_bars_applied(), 0, "{step_context}");
                        verify_closed(&runtime, &request, &catalog, case, &sim.bars, &step_context);
                        verify_forming(
                            &runtime,
                            &request,
                            case,
                            &sim.bars,
                            forming.as_ref(),
                            &summary,
                            &step_context,
                        );
                    }
                    3 => {
                        // Gap: time jumps by hours or days (exercises VWAP UTC day resets).
                        let gap = match sim.rng.range_usize(3) {
                            0 => 5 * 60_000,
                            1 => 2 * 3_600_000,
                            _ => 26 * 3_600_000,
                        };
                        sim.append_bar(gap);
                        forming = None;
                        let summary = runtime
                            .apply(&request, sim.revision, &sim.bars, None)
                            .expect("gap apply");
                        assert!(
                            !summary.recomputed(),
                            "{step_context}: gap append incremental"
                        );
                        verify_closed(&runtime, &request, &catalog, case, &sim.bars, &step_context);
                    }
                    4 => {
                        // Refetch replacement: replace a suffix with freshly generated bars.
                        let suffix = 1 + sim.rng.range_usize(sim.bars.len().min(8));
                        let keep = sim.bars.len() - suffix;
                        let mut replacement = sim.bars[..keep].to_vec();
                        let mut previous_close =
                            replacement.last().map(ClosedBar::close).unwrap_or(100.0);
                        let mut time = replacement
                            .last()
                            .map(|bar| bar.time() + 60_000)
                            .unwrap_or(START_TIME);
                        for _ in 0..suffix {
                            let bar = random_bar(&mut sim.rng, time, previous_close, false);
                            previous_close = bar.close();
                            time += 60_000;
                            replacement.push(bar);
                        }
                        sim.bars = replacement;
                        sim.previous_close = previous_close;
                        sim.time = time;
                        sim.revision += 3;
                        forming = None;
                        if sim.rng.range_usize(2) == 0 {
                            runtime.invalidate_series(&request_series);
                        }
                        let summary = runtime
                            .apply(&request, sim.revision, &sim.bars, None)
                            .expect("refetch apply");
                        assert!(
                            summary.recomputed(),
                            "{step_context}: refetch must recompute"
                        );
                        verify_closed(&runtime, &request, &catalog, case, &sim.bars, &step_context);
                    }
                    _ => {
                        // Refetch with a shorter or wholesale different history.
                        let new_len = 20 + sim.rng.range_usize(30);
                        let mut bars = Vec::with_capacity(new_len);
                        let mut previous_close = 50.0 + sim.rng.next_f64() * 100.0;
                        let mut time =
                            START_TIME + (sim.rng.range_usize(90) as i64) * 86_400_000 / 3;
                        for _ in 0..new_len {
                            let bar = random_bar(&mut sim.rng, time, previous_close, false);
                            previous_close = bar.close();
                            time += if sim.rng.range_usize(9) == 0 {
                                7_200_000
                            } else {
                                60_000
                            };
                            bars.push(bar);
                        }
                        sim.bars = bars;
                        sim.previous_close = previous_close;
                        sim.time = time;
                        sim.revision += 1 + sim.rng.next_u64() % 5;
                        forming = None;
                        if sim.rng.range_usize(2) == 0 {
                            runtime.invalidate_series(&request_series);
                        }
                        let summary = runtime
                            .apply(&request, sim.revision, &sim.bars, None)
                            .expect("replacement apply");
                        assert!(
                            summary.recomputed(),
                            "{step_context}: replacement must recompute"
                        );
                        verify_closed(&runtime, &request, &catalog, case, &sim.bars, &step_context);
                    }
                }
                // No-lookahead sanity: cached values length equals the closed bar count and
                // validates (NaN warmup prefix only).
                let output = runtime.output(&request).expect("output");
                output
                    .validate(definition.descriptor(), sim.bars.len())
                    .unwrap_or_else(|error| panic!("{step_context}: {error}"));
            }
        }
    }
}

#[test]
fn runtime_queued_jobs_match_direct_apply_results() {
    let catalog = catalog();
    let mut runtime = IndicatorRuntime::new(RuntimeConfig::new(32, 32)).expect("runtime");
    let mut rng = Lcg::new(0xABCDEF);
    let mut bars = Vec::new();
    let mut previous_close = 200.0;
    let mut time = START_TIME;
    for index in 0..90 {
        let bar = random_bar(&mut rng, time, previous_close, index % 13 == 1);
        previous_close = bar.close();
        time += 60_000;
        bars.push(bar);
    }
    let shared = Arc::new(bars.clone());
    let cases = study_cases(&catalog);
    for (index, case) in cases.iter().enumerate() {
        let request = StudyRequest::new(case.indicator, series(), case.settings.clone());
        runtime
            .submit(request.clone(), index as u64 + 1, Arc::clone(&shared), None)
            .expect("submit");
    }
    let outcomes = runtime.run_pending(64);
    assert_eq!(outcomes.len(), cases.len());
    for outcome in &outcomes {
        assert!(
            matches!(outcome, ochart_indicators::JobOutcome::Completed { .. }),
            "unexpected outcome: {outcome:?}"
        );
    }
    for case in &cases {
        let request = StudyRequest::new(case.indicator, series(), case.settings.clone());
        verify_closed(&runtime, &request, &catalog, case, &bars, "queued job");
    }
}
