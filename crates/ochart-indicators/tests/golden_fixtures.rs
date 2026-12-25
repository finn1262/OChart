//! Golden tests against the committed Python reference fixtures plus hand-checked small vectors.

#![forbid(unsafe_code)]

mod support;

use ochart_sdk::{INDICATOR_CONTRACT_VERSION, InputValue, PlotPlacement, StudySettings};
use support::{
    Fixture, assert_close, assert_series_close, load_fixture, parse_fixture, settings_from_fixture,
};

use ochart_indicators::BuiltinCatalog;

const REFERENCE_RELATIVE_TOLERANCE: f64 = 1e-8;

const FIXTURE_SOURCES: &[(&str, &str)] = &[
    (
        "small_vectors.json",
        include_str!("../../../fixtures/indicators/small_vectors.json"),
    ),
    (
        "synthetic_seeds.json",
        include_str!("../../../fixtures/indicators/synthetic_seeds.json"),
    ),
    (
        "settings_variants.json",
        include_str!("../../../fixtures/indicators/settings_variants.json"),
    ),
];

fn check_fixture(name: &str, fixture: &Fixture) {
    let catalog = BuiltinCatalog::new().expect("catalog");
    assert_eq!(fixture.format_version, 1, "{name}: format version");
    assert!(!fixture.cases.is_empty(), "{name}: no cases");

    for case in &fixture.cases {
        for study in &case.studies {
            let definition = catalog.get(&study.indicator).unwrap_or_else(|| {
                panic!(
                    "{name}/{}: unknown indicator '{}'",
                    case.name, study.indicator
                )
            });
            let descriptor = definition.descriptor();
            assert_eq!(
                descriptor.contract_version(),
                INDICATOR_CONTRACT_VERSION,
                "{name}/{}: contract version",
                case.name
            );
            let settings: StudySettings =
                settings_from_fixture(descriptor.clone(), &study.settings)
                    .unwrap_or_else(|error| panic!("{name}/{}: {error}", case.name));
            let output = definition
                .compute(&case.bars, &settings)
                .unwrap_or_else(|error| panic!("{name}/{}: compute failed: {error}", case.name));
            output
                .validate(descriptor, case.bars.len())
                .unwrap_or_else(|error| panic!("{name}/{}: invalid output: {error}", case.name));
            assert_eq!(
                output.plots().len(),
                study.plots.len(),
                "{name}/{}/{}: plot count",
                case.name,
                study.indicator
            );
            for plot in output.plots() {
                let reference = study.plots.get(plot.plot_id()).unwrap_or_else(|| {
                    panic!(
                        "{name}/{}/{}: fixture missing plot '{}'",
                        case.name,
                        study.indicator,
                        plot.plot_id()
                    )
                });
                assert_series_close(
                    reference,
                    plot.values(),
                    REFERENCE_RELATIVE_TOLERANCE,
                    &format!(
                        "{name}/{}/{}/{}/values",
                        case.name,
                        study.indicator,
                        plot.plot_id()
                    ),
                )
                .unwrap_or_else(|error| panic!("{error}"));
            }
        }
    }
}

#[test]
fn golden_small_vectors_match_python_reference() {
    let fixture = load_fixture("small_vectors.json");
    check_fixture("small_vectors.json", &fixture);
}

#[test]
fn golden_synthetic_seeds_match_python_reference() {
    let fixture = load_fixture("synthetic_seeds.json");
    check_fixture("synthetic_seeds.json", &fixture);
}

#[test]
fn golden_settings_variants_match_python_reference() {
    let fixture = load_fixture("settings_variants.json");
    check_fixture("settings_variants.json", &fixture);
}

#[test]
fn embedded_fixture_copies_match_disk_files() {
    for (name, embedded) in FIXTURE_SOURCES {
        let disk = std::fs::read_to_string(support::fixture_path(name)).expect("fixture readable");
        assert_eq!(
            &disk, embedded,
            "{name}: committed fixture and embedded copy differ"
        );
        let parsed = parse_fixture(embedded).expect("embedded fixture parses");
        assert!(!parsed.cases.is_empty());
    }
}

#[test]
fn all_nine_builtins_are_covered_by_default_fixtures() {
    let catalog = BuiltinCatalog::new().expect("catalog");
    let expected_ids = [
        "atr",
        "bollinger",
        "ema",
        "macd",
        "rsi",
        "sma",
        "stochastic",
        "volume",
        "vwap",
    ];
    let actual_ids: Vec<&str> = catalog.ids().collect();
    assert_eq!(actual_ids, expected_ids);
    assert_eq!(catalog.len(), 9);
    assert!(!catalog.is_empty());

    let fixture = load_fixture("synthetic_seeds.json");
    let mut covered: Vec<&str> = Vec::new();
    for case in &fixture.cases {
        for study in &case.studies {
            covered.push(study.indicator.as_str());
            let descriptor = catalog.get(&study.indicator).expect("builtin").descriptor();
            // Default cases carry every default setting.
            let defaults = StudySettings::from_defaults(descriptor);
            assert_eq!(study.settings.len(), descriptor.inputs().len());
            for (key, _default) in defaults.iter() {
                assert!(
                    study.settings.contains_key(key),
                    "{}/{} missing {key}",
                    case.name,
                    study.indicator
                );
            }
        }
    }
    covered.sort_unstable();
    covered.dedup();
    assert_eq!(covered, expected_ids);
}

#[test]
fn descriptors_declare_expected_placement_and_plots() {
    let catalog = BuiltinCatalog::new().expect("catalog");
    let overlay = ["bollinger", "ema", "sma", "vwap"];
    for id in catalog.ids() {
        let definition = catalog.get(id).expect("builtin");
        let descriptor = definition.descriptor();
        assert!(!descriptor.name().is_empty());
        assert!(!descriptor.description().is_empty());
        assert_eq!(descriptor.contract_version(), 1);
        let expected_placement = if overlay.contains(&id) {
            PlotPlacement::Overlay
        } else {
            PlotPlacement::OwnPane
        };
        for plot in descriptor.plots() {
            assert_eq!(
                plot.placement(),
                expected_placement,
                "indicator {id} plot {} placement",
                plot.id()
            );
        }
    }
    let bollinger = catalog.get("bollinger").expect("bollinger").descriptor();
    let plot_ids: Vec<&str> = bollinger.plots().iter().map(|plot| plot.id()).collect();
    assert_eq!(plot_ids, ["middle", "upper", "lower"]);
    let macd = catalog.get("macd").expect("macd").descriptor();
    let plot_ids: Vec<&str> = macd.plots().iter().map(|plot| plot.id()).collect();
    assert_eq!(plot_ids, ["macd", "signal", "histogram"]);
    let stochastic = catalog.get("stochastic").expect("stochastic").descriptor();
    let plot_ids: Vec<&str> = stochastic.plots().iter().map(|plot| plot.id()).collect();
    assert_eq!(plot_ids, ["k", "d"]);
    let volume = catalog.get("volume").expect("volume").descriptor();
    let plot_ids: Vec<&str> = volume.plots().iter().map(|plot| plot.id()).collect();
    assert_eq!(plot_ids, ["volume", "volume_ma"]);
}

#[test]
fn hand_pinned_small_vectors() {
    // Hand-derived expectations on the small_hand_checked series:
    // closes = [10, 11, 10.5, 12, 13, 12.5, 14, 13.5, 15, 16, 15.5, 17]
    // volumes = [100, 200, 0, 150, 300, 250, 400, 0, 500, 450, 350, 600]
    // Bars open at 23:50 UTC so index 10 crosses into the next UTC day.
    let fixture = load_fixture("small_vectors.json");
    let case = fixture
        .cases
        .iter()
        .find(|case| case.name == "small_hand_checked")
        .expect("small_hand_checked case");
    let bars = &case.bars;
    assert_eq!(bars.len(), 12);
    let catalog = BuiltinCatalog::new().expect("catalog");

    let compute = |id: &str| {
        let definition = catalog.get(id).expect("builtin");
        let overrides = case
            .studies
            .iter()
            .find(|study| study.indicator == id)
            .expect("study in fixture")
            .settings
            .clone();
        let settings =
            settings_from_fixture(definition.descriptor().clone(), &overrides).expect("settings");
        let output = definition.compute(bars, &settings).expect("compute");
        output
            .validate(definition.descriptor(), bars.len())
            .expect("valid output");
        output
    };

    // SMA(3): idx 2 = (10 + 11 + 10.5) / 3; idx 3 = (11 + 10.5 + 12) / 3.
    let sma = compute("sma");
    let values = sma.plot("sma").expect("sma").values();
    assert!(values[0].is_nan() && values[1].is_nan());
    assert_close(10.5, values[2], 1e-12, "sma[2]").expect("sma2");
    assert_close(33.5 / 3.0, values[3], 1e-12, "sma[3]").expect("sma3");

    // EMA(4): seed idx 3 = mean(10, 11, 10.5, 12) = 10.875; idx 4 = 0.4 * 13 + 0.6 * 10.875 = 11.725.
    let ema = compute("ema");
    let values = ema.plot("ema").expect("ema").values();
    assert!(values[2].is_nan());
    assert_close(10.875, values[3], 1e-12, "ema[3]").expect("ema3");
    assert_close(11.725, values[4], 1e-12, "ema[4]").expect("ema4");

    // VWAP(utc_day): idx 0 typical = (10.5 + 9.5 + 10) / 3 = 10; idx 1 averages typical 32/3 at volume 200.
    let vwap = compute("vwap");
    let values = vwap.plot("vwap").expect("vwap").values();
    assert_close(10.0, values[0], 1e-12, "vwap[0]").expect("vwap0");
    let expected_vwap_1 = (10.0 * 100.0 + (32.0 / 3.0) * 200.0) / 300.0;
    assert_close(expected_vwap_1, values[1], 1e-12, "vwap[1]").expect("vwap1");
    // idx 10 starts a new UTC day: resets to typical (16.5 + 15.0 + 15.5) / 3 = 47/3.
    assert_close(47.0 / 3.0, values[10], 1e-12, "vwap[10]").expect("vwap10");

    // Bollinger(4, 2): middle idx 3 = mean(10, 11, 10.5, 12) = 10.875.
    let bollinger = compute("bollinger");
    let middle = bollinger.plot("middle").expect("middle").values();
    assert!(middle[2].is_nan());
    assert_close(10.875, middle[3], 1e-12, "bollinger.middle[3]").expect("boll3");

    // RSI(3): first three changes are +1, -0.5, +1.5 -> avg gain 5/6, avg loss 1/6, RS = 5 -> 100 - 100/6.
    let rsi = compute("rsi");
    let values = rsi.plot("rsi").expect("rsi").values();
    assert!(values[2].is_nan());
    assert_close(100.0 - 100.0 / 6.0, values[3], 1e-12, "rsi[3]").expect("rsi3");

    // MACD(3, 6, 2): MACD starts once slow EMA(6) seeds at idx 5; signal at idx 6; histogram = macd - signal.
    let macd = compute("macd");
    let line = macd.plot("macd").expect("macd").values();
    let signal = macd.plot("signal").expect("signal").values();
    let histogram = macd.plot("histogram").expect("hist").values();
    assert!(line[4].is_nan());
    assert!(line[5].is_finite());
    assert!(signal[5].is_nan());
    assert!(signal[6].is_finite());
    assert_close(line[6] - signal[6], histogram[6], 1e-12, "macd.hist[6]").expect("macd hist");

    // ATR(3): TR values 1.0, 2.0, 1.5 seed to 1.5 at idx 2; idx 3 uses Wilder smoothing.
    let atr = compute("atr");
    let values = atr.plot("atr").expect("atr").values();
    assert!(values[1].is_nan());
    assert_close(1.5, values[2], 1e-12, "atr[2]").expect("atr2");
    // TR idx3: open 10.5, close 12, high 12.5, low 10.0; prev close 10.5 -> max(2.5, 2.0, 0.5) = 2.5.
    assert_close((1.5 * 2.0 + 2.5) / 3.0, values[3], 1e-12, "atr[3]").expect("atr3");

    // Stochastic(4, 2, 2): raw %K from idx 3, smoothed K from idx 4, D from idx 5.
    let stochastic = compute("stochastic");
    let k = stochastic.plot("k").expect("k").values();
    let d = stochastic.plot("d").expect("d").values();
    assert!(k[3].is_nan());
    assert!(k[4].is_finite());
    assert!(d[4].is_nan());
    assert!(d[5].is_finite());

    // Volume(3): histogram is raw bar volume; MA(3) at idx 2 = (100 + 200 + 0) / 3 = 100.
    let volume = compute("volume");
    let histogram = volume.plot("volume").expect("volume").values();
    let average = volume.plot("volume_ma").expect("volume_ma").values();
    assert_eq!(histogram[2], 0.0);
    assert_close(100.0, average[2], 1e-12, "volume_ma[2]").expect("vol ma");
    assert!(average[1].is_nan());
}

#[test]
fn invalid_settings_are_rejected_by_every_builtin() {
    let catalog = BuiltinCatalog::new().expect("catalog");
    let bars = [ochart_core::ClosedBar::new(0, 1.0, 2.0, 0.5, 1.5, 10.0).expect("bar")];
    for id in catalog.ids() {
        let definition = catalog.get(id).expect("builtin");
        let empty = StudySettings::new();
        assert!(
            definition.compute(&bars, &empty).is_err(),
            "{id} must reject empty settings"
        );
        let defaults = StudySettings::from_defaults(definition.descriptor());
        let bogus = defaults
            .clone()
            .with_value("no_such_input", InputValue::Bool(true));
        assert!(
            definition.compute(&bars, &bogus).is_err(),
            "{id} must reject unknown settings"
        );
    }
}
