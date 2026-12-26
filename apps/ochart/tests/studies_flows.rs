//! Studies UI + compute wiring integration tests: add/remove all nine built-ins, descriptor
//! settings editor validation, overlay/own-pane plots, legends, background compute, incremental
//! updates, compute-swarm execution and diagnostics comparison.

mod common;

use std::time::Duration;

use common::{TestApp, TestRoot};
use ochart::commands::{
    CMD_DIAGNOSTICS, CMD_STUDIES_PANEL, CMD_STUDY_TOGGLE_SWARM, study_add_command,
};
use ochart::ids;
use ochart::state::{BUILTIN_STUDIES, DEMO_END_TIME_MS, Dialog};
use ochart::studies::{StudyStatus, validate_study_settings};
use ochart_core::{ClosedBar, SeriesKey, Timeframe};
use ochart_data::demo_bars;
use ochart_indicators::{AgentRole, BuiltinCatalog, REVIEW_RELATIVE_TOLERANCE, plots_agree};
use ochart_platform::{Key, Modifiers};
use ochart_sdk::{InputValue, PlotSeries, StudySettings};

const BARS: usize = 300;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn demo_key(symbol: &str, timeframe: Timeframe) -> SeriesKey {
    SeriesKey::new("DEMO", symbol, timeframe).expect("series key")
}

fn batch_plots(
    indicator_id: &str,
    bars: &[ClosedBar],
    settings: &StudySettings,
) -> Vec<PlotSeries> {
    let catalog = BuiltinCatalog::new().expect("catalog");
    let definition = catalog.get(indicator_id).expect("builtin");
    definition
        .compute(bars, settings)
        .expect("batch compute")
        .plots()
        .to_vec()
}

fn wait_studies(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(25), |app| {
        let studies = app.app.pane_studies(0);
        !studies.is_empty()
            && studies
                .iter()
                .all(|study| !matches!(study.status, StudyStatus::Loading))
    });
}

fn add_study(t: &mut TestApp, key: &str) {
    let before = t.app.pane_studies(0).len();
    assert!(t.app.run_command(&study_add_command(key)));
    t.wait_until(Duration::from_secs(25), |app| {
        let studies = app.app.pane_studies(0);
        studies.len() == before + 1
            && studies
                .iter()
                .all(|study| !matches!(study.status, StudyStatus::Loading))
    });
}

fn set_numeric_field(t: &mut TestApp, widget: ochart_ui::Id, text: &str) {
    t.click_id_at(widget, 0.2, 0.5);
    t.events.push(ochart_platform::InputEvent::KeyDown {
        key: Key::Char('a'),
        modifiers: ctrl(),
        repeat: false,
    });
    t.events.push(ochart_platform::InputEvent::KeyUp {
        key: Key::Char('a'),
        modifiers: ctrl(),
    });
    t.events
        .push(ochart_platform::InputEvent::TextInput(text.to_owned()));
    t.frame();
    t.key(Key::Enter);
}

#[test]
fn add_all_nine_studies_match_batch_and_render_overlay_and_own_pane_plots() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let bars = demo_bars(&demo_key("BTCUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);
    assert_eq!(bars.len(), BARS);
    let baseline_items = t.output().display_list.len();

    for (key, _label, _placement) in BUILTIN_STUDIES {
        add_study(&mut t, key);
        let studies = t.app.pane_studies(0);
        let study = studies
            .iter()
            .find(|study| study.indicator_id == key)
            .unwrap_or_else(|| panic!("study {key} present"));
        assert_eq!(
            study.status,
            StudyStatus::Ready,
            "{key}: {:?}",
            study.status
        );
        let expected = batch_plots(key, &bars, &study.settings);
        plots_agree(&expected, &study.plots, 1e-12)
            .unwrap_or_else(|error| panic!("{key} differs from batch: {error}"));
        assert!(study.revision > 0);
    }
    let studies = t.app.pane_studies(0);
    assert_eq!(studies.len(), 9);
    let mut ids: Vec<&str> = studies.iter().map(|study| study.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 9, "study ids unique");

    // Descriptor placements: overlays vs own panes in the engine chart.
    let chart = t.app.pane_chart(0).unwrap();
    let engine_pane = &chart.panes[0];
    let catalog = BuiltinCatalog::new().unwrap();
    let mut expected_overlay = 0usize;
    let mut expected_own = 0usize;
    for study in studies {
        let descriptor = catalog.get(&study.indicator_id).unwrap().descriptor();
        for plot in descriptor.plots() {
            match plot.placement() {
                ochart_sdk::PlotPlacement::Overlay => expected_overlay += 1,
                ochart_sdk::PlotPlacement::OwnPane => expected_own += 1,
            }
        }
    }
    let overlay = engine_pane
        .studies
        .iter()
        .filter(|plot| plot.placement == ochart_engine::PlotPlacement::Overlay)
        .count();
    let own = engine_pane
        .studies
        .iter()
        .filter(|plot| plot.placement == ochart_engine::PlotPlacement::OwnPane)
        .count();
    assert_eq!(overlay, expected_overlay);
    assert_eq!(own, expected_own);
    let own_groups = engine_pane.own_pane_study_ids();
    assert_eq!(
        own_groups.len(),
        5,
        "five own-pane study groups: {own_groups:?}"
    );
    for expected in [
        "RelativeStrengthIndex",
        "MACD",
        "AverageTrueRange",
        "StochasticOscillator",
        "Volume",
    ] {
        assert!(
            own_groups.iter().any(|id| id == expected),
            "missing own pane {expected}: {own_groups:?}"
        );
    }

    // Display list: legends + study plots + own-pane titles are rendered by the engine.
    t.frame();
    let out = t.output();
    let text_items: Vec<&str> = out
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            ochart_render::DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    for title in [
        "RelativeStrengthIndex",
        "MACD",
        "AverageTrueRange",
        "StochasticOscillator",
        "Volume",
    ] {
        assert!(
            text_items.contains(&title),
            "own-pane title {title} rendered"
        );
    }
    let legend = t.app.legend_lines(0);
    assert_eq!(legend.len(), 9, "legend lines: {legend:?}");
    for study in t.app.pane_studies(0) {
        assert!(
            legend.iter().any(|line| line.starts_with(&study.name)),
            "legend missing {}: {legend:?}",
            study.name
        );
    }
    assert!(
        out.display_list.len() > baseline_items + 20,
        "display list grew: {} -> {}",
        baseline_items,
        out.display_list.len()
    );

    // A duplicate study gets a distinct id (SMA.2) and computes independently.
    add_study(&mut t, "sma");
    let studies = t.app.pane_studies(0);
    assert_eq!(studies.len(), 10);
    assert_eq!(studies[9].id, "SimpleMovingAverage.2");
    assert_eq!(studies[9].status, StudyStatus::Ready);

    // Removing a study removes its plots and is undoable.
    t.app.run_command(CMD_STUDIES_PANEL);
    assert_eq!(t.app.dialog(), Some(Dialog::Studies));
    t.click_id(ids::studies_row_remove(9));
    assert_eq!(t.app.pane_studies(0).len(), 9);
    assert!(t.app.undo());
    assert_eq!(t.app.pane_studies(0).len(), 10);
    assert!(matches!(
        t.app.pane_studies(0)[9].status,
        StudyStatus::Loading | StudyStatus::Ready
    ));
    wait_studies(&mut t);
    assert_eq!(t.app.pane_studies(0)[9].status, StudyStatus::Ready);
}

#[test]
fn descriptor_settings_validation_rejects_invalid_values() {
    let catalog = BuiltinCatalog::new().expect("catalog");
    let sma = catalog.get("sma").unwrap().descriptor().clone();
    assert!(validate_study_settings(&catalog, "sma", &StudySettings::from_defaults(&sma)).is_ok());
    // Out of bounds (period min is 1).
    let low = StudySettings::from_defaults(&sma).with_value("period", InputValue::Int(0));
    assert!(validate_study_settings(&catalog, "sma", &low).is_err());
    // Wrong kind.
    let wrong = StudySettings::from_defaults(&sma).with_value("period", InputValue::Float(5.0));
    assert!(validate_study_settings(&catalog, "sma", &wrong).is_err());
    // Unknown key.
    let unknown = StudySettings::from_defaults(&sma).with_value("bogus", InputValue::Int(5));
    assert!(validate_study_settings(&catalog, "sma", &unknown).is_err());
    // Invalid choice for VWAP anchor.
    let vwap = catalog.get("vwap").unwrap().descriptor().clone();
    let bad_choice = StudySettings::from_defaults(&vwap)
        .with_value("anchor", InputValue::Choice(String::from("weekly")));
    assert!(validate_study_settings(&catalog, "vwap", &bad_choice).is_err());
    // Semantic constraint: MACD fast period must be below slow period.
    let macd = catalog.get("macd").unwrap().descriptor().clone();
    let bad_macd = StudySettings::from_defaults(&macd)
        .with_value("fast_period", InputValue::Int(40))
        .with_value("slow_period", InputValue::Int(26));
    let error = validate_study_settings(&catalog, "macd", &bad_macd).unwrap_err();
    assert!(!error.is_empty());
    // Unknown indicator id.
    assert!(validate_study_settings(&catalog, "nope", &StudySettings::new()).is_err());
}

#[test]
fn study_settings_editor_applies_validates_resets_and_cancels() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    add_study(&mut t, "sma");
    let bars = demo_bars(&demo_key("BTCUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);

    // Open editor from the Studies panel and set SMA period to 7.
    t.app.run_command(CMD_STUDIES_PANEL);
    t.click_id(ids::studies_row_settings(0));
    assert_eq!(t.app.dialog(), Some(Dialog::StudySettings));
    let (pane, instance_id, draft) = t.app.study_editor_draft().expect("editor open");
    assert_eq!((pane, instance_id.as_str()), (0, "SimpleMovingAverage"));
    assert!(draft.contains("period=20"), "draft: {draft}");
    assert!(t.semantics_text().contains("Simple Moving Average"));
    set_numeric_field(&mut t, ids::study_editor_input("period"), "7");
    let (_, _, draft) = t.app.study_editor_draft().expect("editor open");
    assert!(draft.contains("period=7"), "draft after edit: {draft}");
    t.click_id(ids::study_editor_apply());
    assert_eq!(t.app.dialog(), None);
    assert_eq!(t.app.study_editor_draft(), None);
    let study = &t.app.pane_studies(0)[0];
    assert_eq!(study.settings.get_int("period").unwrap(), 7);
    wait_studies(&mut t);
    let study = &t.app.pane_studies(0)[0];
    let expected = batch_plots("sma", &bars, &study.settings);
    plots_agree(&expected, &study.plots, 1e-12).expect("SMA(7) matches batch");

    // Invalid semantic change in MACD keeps the editor open and shows the error.
    add_study(&mut t, "macd");
    let macd_index = t
        .app
        .pane_studies(0)
        .iter()
        .position(|study| study.indicator_id == "macd")
        .unwrap();
    t.app.run_command(CMD_STUDIES_PANEL);
    t.click_id(ids::studies_row_settings(macd_index));
    assert_eq!(t.app.dialog(), Some(Dialog::StudySettings));
    set_numeric_field(&mut t, ids::study_editor_input("fast_period"), "40");
    let error = t.app.study_editor_error().expect("validation error shown");
    assert!(!error.is_empty());
    assert!(t.semantics_text().contains("Invalid settings"));
    let (_, _, draft) = t.app.study_editor_draft().expect("editor open");
    assert!(draft.contains("fast_period=40"), "draft: {draft}");
    t.click_id(ids::study_editor_apply());
    assert_eq!(
        t.app.dialog(),
        Some(Dialog::StudySettings),
        "Apply must not close on invalid input"
    );
    assert_eq!(
        t.app.pane_studies(0)[macd_index]
            .settings
            .get_int("fast_period")
            .unwrap(),
        12,
        "invalid draft must not change the study"
    );
    // Reset to defaults clears the error and restores the default draft.
    t.click_id(ids::study_editor_reset());
    assert!(t.app.study_editor_error().is_none());
    let (_, _, draft) = t.app.study_editor_draft().expect("editor open");
    assert!(draft.contains("fast_period=12"), "reset draft: {draft}");
    assert!(draft.contains("slow_period=26"), "reset draft: {draft}");
    // Cancel in RSI leaves the settings untouched.
    t.click_id(ids::study_editor_cancel());
    assert_eq!(t.app.dialog(), None);
    add_study(&mut t, "rsi");
    let rsi_index = t
        .app
        .pane_studies(0)
        .iter()
        .position(|study| study.indicator_id == "rsi")
        .unwrap();
    let rsi_id = t.app.pane_studies(0)[rsi_index].id.clone();
    assert_eq!(rsi_id, "RelativeStrengthIndex");
    t.app.run_command(CMD_STUDIES_PANEL);
    t.click_id(ids::studies_row_settings(rsi_index));
    set_numeric_field(&mut t, ids::study_editor_input("period"), "5");
    assert!(
        t.app
            .study_editor_draft()
            .expect("draft")
            .2
            .contains("period=5")
    );
    t.click_id(ids::study_editor_cancel());
    assert_eq!(t.app.dialog(), None);
    assert_eq!(
        t.app.pane_studies(0)[rsi_index]
            .settings
            .get_int("period")
            .unwrap(),
        14
    );
    // Choice input (VWAP anchor) switches between utc_day and continuous.
    add_study(&mut t, "vwap");
    let vwap_index = t
        .app
        .pane_studies(0)
        .iter()
        .position(|study| study.indicator_id == "vwap")
        .unwrap();
    t.app.run_command(CMD_STUDIES_PANEL);
    t.click_id(ids::studies_row_settings(vwap_index));
    assert_eq!(t.app.dialog(), Some(Dialog::StudySettings));
    t.choose_dropdown(ids::study_editor_input("anchor"), 1);
    assert!(
        t.app
            .study_editor_draft()
            .expect("draft")
            .2
            .contains("anchor=continuous")
    );
    t.click_id(ids::study_editor_apply());
    assert_eq!(
        t.app.pane_studies(0)[vwap_index]
            .settings
            .get_choice("anchor")
            .unwrap(),
        "continuous"
    );
    wait_studies(&mut t);
    assert_eq!(t.app.pane_studies(0)[vwap_index].status, StudyStatus::Ready);
}

#[test]
fn legend_follows_crosshair_and_shows_dash_during_warmup() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    add_study(&mut t, "sma");
    let bars = demo_bars(&demo_key("BTCUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);
    let settings = t.app.pane_studies(0)[0].settings.clone();
    let expected = batch_plots("sma", &bars, &settings);
    let values = expected[0].values();

    t.frame();
    let legend_last = t.app.legend_lines(0);
    assert_eq!(legend_last.len(), 1);
    assert!(
        legend_last[0].starts_with("Simple Moving Average "),
        "{legend_last:?}"
    );
    let shown_last: f64 = legend_last[0]
        .strip_prefix("Simple Moving Average ")
        .unwrap()
        .parse()
        .expect("numeric legend value");
    assert!(
        (shown_last - values[BARS - 1]).abs() < 0.01,
        "last legend {shown_last} vs {}",
        values[BARS - 1]
    );

    // Hover mid-plot: legend follows the crosshair bar.
    let plot = t
        .app
        .pane_chart(0)
        .unwrap()
        .plot_rect(0)
        .expect("plot rect");
    t.mouse_move(plot.x + plot.w * 0.45, plot.y + plot.h * 0.4);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair active");
    let hovered = info.bar_index.expect("bar under crosshair");
    let legend_hover = t.app.legend_lines(0);
    let shown_hover: f64 = legend_hover[0]
        .strip_prefix("Simple Moving Average ")
        .unwrap()
        .parse()
        .expect("numeric legend");
    assert!(
        (shown_hover - values[hovered]).abs() < 0.01,
        "hover legend {shown_hover} vs bar {hovered} value {}",
        values[hovered]
    );
    assert!(
        (shown_hover - shown_last).abs() > 1e-6
            || (values[hovered] - values[BARS - 1]).abs() < 1e-6,
        "legend should change with the crosshair"
    );

    // Hovering an empty extrapolated slot to the right of the last candle returns the study
    // legend to the latest bar; leaving the chart keeps the latest-bar legend.
    let tf = t
        .app
        .pane_chart(0)
        .unwrap()
        .transform(0)
        .expect("transform");
    let total = t.app.pane_chart(0).unwrap().panes[0].series.total_slots();
    let empty_slot = total + 2;
    let empty_x = tf.index_to_x(empty_slot as f32) + 1.0;
    let empty_y = plot.y + plot.h * 0.4;
    assert!(
        plot.contains(empty_x, empty_y),
        "empty slot centre must be inside the plot"
    );
    t.mouse_move(empty_x, empty_y);
    t.frame();
    t.frame();
    let empty_info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair over empty slot");
    assert_eq!(empty_info.bar_index, Some(empty_slot));
    assert!(empty_info.bar.is_none());
    assert_eq!(empty_info.time, Some(tf.index_to_time(empty_slot as f32)));
    assert_eq!(
        t.app.legend_lines(0),
        legend_last,
        "empty slot legend must return to the latest bar"
    );
    t.mouse_move(4.0, 4.0);
    t.frame();
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().crosshair_info().is_none());
    assert_eq!(t.app.legend_lines(0), legend_last);

    // A long-period study is in warmup at the hovered bar: NaN renders as a dash.
    add_study(&mut t, "sma");
    let index = t.app.pane_studies(0).len() - 1;
    t.app.run_command(CMD_STUDIES_PANEL);
    t.click_id(ids::studies_row_settings(index));
    set_numeric_field(&mut t, ids::study_editor_input("period"), "500");
    t.click_id(ids::study_editor_apply());
    wait_studies(&mut t);
    let legend = t.app.legend_lines(0);
    assert_eq!(legend.len(), 2);
    assert_eq!(
        legend[1], "Simple Moving Average --",
        "warmup value must render as dash"
    );
    t.frame();
    let texts: Vec<String> = t
        .output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            ochart_render::DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|text| text == "Simple Moving Average --"),
        "legend overlay rendered: {texts:?}"
    );
}

#[test]
fn series_change_clears_stale_study_values_and_recomputes() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    add_study(&mut t, "sma");
    add_study(&mut t, "rsi");
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|s| s.status == StudyStatus::Ready)
    );
    assert_eq!(t.app.pane_chart(0).unwrap().panes[0].studies.len(), 2);

    // Switching the symbol invalidates values immediately: never show stale numbers.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    for study in t.app.pane_studies(0) {
        assert_eq!(study.status, StudyStatus::Loading);
        assert!(study.plots.is_empty());
    }
    assert!(
        t.app
            .pane_chart(0)
            .unwrap()
            .panes
            .first()
            .is_none_or(|pane| pane.studies.is_empty())
    );
    assert!(
        t.app
            .legend_lines(0)
            .iter()
            .all(|line| line.ends_with("calculating..."))
    );
    t.wait_ready();
    wait_studies(&mut t);
    let bars = demo_bars(&demo_key("ETHUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);
    for study in t.app.pane_studies(0) {
        assert_eq!(study.status, StudyStatus::Ready);
        let expected = batch_plots(&study.indicator_id, &bars, &study.settings);
        plots_agree(&expected, &study.plots, 1e-12)
            .unwrap_or_else(|error| panic!("{}: {error}", study.indicator_id));
    }
    // Timeframe change also clears and recomputes.
    assert!(t.app.set_active_pane_timeframe(Timeframe::M5));
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|s| s.status == StudyStatus::Loading)
    );
    t.wait_ready();
    wait_studies(&mut t);
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|s| s.status == StudyStatus::Ready)
    );
}

#[test]
fn reorder_and_undo_studies_and_swarm_execution_with_diagnostics() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    add_study(&mut t, "sma");
    add_study(&mut t, "rsi");
    assert!(
        t.app.swarm_last().is_none(),
        "runtime path must not report swarm runs"
    );

    // Reorder within the active pane and undo.
    t.app.run_command(CMD_STUDIES_PANEL);
    assert_eq!(t.app.pane_studies(0)[0].indicator_id, "sma");
    t.click_id(ids::studies_row_down(0));
    assert_eq!(t.app.pane_studies(0)[0].indicator_id, "rsi");
    assert_eq!(t.app.pane_studies(0)[1].indicator_id, "sma");
    assert!(t.app.undo());
    assert_eq!(t.app.pane_studies(0)[0].indicator_id, "sma");
    assert_eq!(t.app.pane_studies(0)[1].indicator_id, "rsi");
    wait_studies(&mut t);

    // Enabling the compute swarm immediately clears values and recomputes through it.
    t.app.run_command(CMD_STUDY_TOGGLE_SWARM);
    assert!(t.app.settings().study_swarm_enabled);
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Loading),
        "toggling swarm clears previous runtime values"
    );
    assert_eq!(t.app.pane_chart(0).unwrap().panes[0].studies.len(), 0);
    wait_studies(&mut t);
    assert!(!t.app.pane_studies(0).is_empty());
    let info = t.app.swarm_last().expect("swarm run recorded").clone();
    assert_eq!(info.items, 2);
    assert_eq!(info.workers, t.app.settings().swarm_workers as usize);
    assert_eq!(info.budget_units, t.app.settings().swarm_budget_units);
    assert!(info.total_cost_units > 0);
    assert!(!info.fallback_to_single);
    assert!(!info.logs.is_empty());
    assert!(
        info.logs
            .iter()
            .any(|entry| entry.role() == AgentRole::Producer)
    );
    assert!(
        info.logs
            .iter()
            .any(|entry| entry.role() == AgentRole::Reviewer)
    );
    let bars = demo_bars(&demo_key("BTCUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);
    for study in t.app.pane_studies(0) {
        assert_eq!(study.status, StudyStatus::Ready);
        let expected = batch_plots(&study.indicator_id, &bars, &study.settings);
        plots_agree(&expected, &study.plots, REVIEW_RELATIVE_TOLERANCE)
            .unwrap_or_else(|error| panic!("swarm {}: {error}", study.indicator_id));
    }

    // Diagnostics dialog lists logs/cost/fallback and runs the comparison.
    t.key(Key::Escape);
    t.app.run_command(CMD_DIAGNOSTICS);
    assert_eq!(t.app.dialog(), Some(Dialog::Diagnostics));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Compute diagnostics"), "{text}");
    assert!(text.contains("total cost"));
    assert!(text.contains("fallback to single"));
    assert!(text.contains("producer"));
    assert!(text.contains("reviewer"));
    t.click_id(ids::diagnostics_compare());
    // The background compare worker can finish before click_id's two frames return, so wait
    // deterministically for the result instead of asserting an immediate None.
    t.wait_until(Duration::from_secs(30), |app| {
        app.app.swarm_compare_result().is_some()
    });
    let result = t.app.swarm_compare_result().expect("comparison").clone();
    assert_eq!(result.items, 2);
    assert_eq!(result.bars, BARS);
    assert!(result.equal, "comparison detail: {}", result.detail);
    assert!(result.detail.contains("agree"), "{}", result.detail);
    assert!(result.swarm_cost_units > 0);
    assert!(result.single_cost_units > 0);
    assert!(!result.logs.is_empty());
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Equal within tolerance: yes"), "{text}");
    assert!(text.contains("swarm") && text.contains("ms"));
    t.click_id(ids::diagnostics_close());
    assert_eq!(t.app.dialog(), None);
    t.frame();
    // Toasts suppressed during the modal are visible again after it closes.
    assert!(t.semantics_text().contains("Study added"));

    // Turning the swarm off recomputes through the incremental runtime again so the status
    // strip never labels runtime results as swarm output.
    t.app.run_command(CMD_STUDY_TOGGLE_SWARM);
    assert!(!t.app.settings().study_swarm_enabled);
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Loading)
    );
    wait_studies(&mut t);
    assert!(
        t.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Ready)
    );
    t.frame();
    assert!(t.semantics_text().contains("Swarm: off"));
}

#[test]
fn swarm_budget_exhaustion_reports_error_state_without_stale_plots() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_swarm_config(2, 100);
    t.app.set_study_swarm_enabled(true);
    // 300 bars => 1 work unit per study; cost per study is 1*(1 retry + 2) + 1 review = 4.
    // With a 100-unit budget only 25 studies fit; the 26th is skipped by the swarm.
    for _ in 0..26 {
        t.app.run_command(&study_add_command("sma"));
    }
    t.wait_until(Duration::from_secs(30), |app| {
        let studies = app.app.pane_studies(0);
        studies.len() == 26
            && studies
                .iter()
                .all(|study| !matches!(study.status, StudyStatus::Loading))
    });
    let studies = t.app.pane_studies(0);
    let errors: Vec<&ochart::studies::StudyInstance> = studies
        .iter()
        .filter(|study| matches!(study.status, StudyStatus::Error(_)))
        .collect();
    assert_eq!(errors.len(), 1, "one study must be skipped by the budget");
    match &errors[0].status {
        StudyStatus::Error(message) => assert!(message.contains("budget"), "{message}"),
        _ => unreachable!(),
    }
    assert!(errors[0].plots.is_empty());
    let chart_plots = &t.app.pane_chart(0).unwrap().panes[0].studies;
    assert_eq!(
        chart_plots.len(),
        25,
        "erroring study must not draw stale plots"
    );
    let legend = t.app.legend_lines(0);
    assert!(
        legend.iter().any(|line| line.ends_with("error")),
        "{legend:?}"
    );
    let info = t.app.swarm_last().expect("swarm info");
    assert!(!info.skipped_items.is_empty());
}

#[test]
fn appending_closed_bar_updates_studies_incrementally() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    add_study(&mut t, "sma");
    let mut bars = demo_bars(&demo_key("BTCUSD", Timeframe::M1), BARS, DEMO_END_TIME_MS);
    assert_eq!(t.app.pane_studies(0)[0].status, StudyStatus::Ready);
    assert_eq!(
        t.app.last_study_incremental(0),
        Some(false),
        "first compute is a full pass"
    );
    let last = bars[BARS - 1];
    let next = ClosedBar::new(
        last.time() + 60_000,
        last.close(),
        last.close() + 1.5,
        last.close() - 1.2,
        last.close() + 0.7,
        42.0,
    )
    .expect("next bar");
    bars.push(next);
    assert!(t.app.append_closed_bar(0, next));
    // Stale values are cleared before the worker replies.
    assert_eq!(t.app.pane_studies(0)[0].status, StudyStatus::Loading);
    assert!(t.app.pane_studies(0)[0].plots.is_empty());
    assert!(t.app.pane_chart(0).unwrap().panes[0].studies.is_empty());
    wait_studies(&mut t);
    assert_eq!(t.app.pane_bar_count(0), BARS + 1);
    assert_eq!(
        t.app.last_study_incremental(0),
        Some(true),
        "append is incremental"
    );
    let study = &t.app.pane_studies(0)[0];
    assert_eq!(study.status, StudyStatus::Ready);
    let expected = batch_plots("sma", &bars, &study.settings);
    plots_agree(&expected, &study.plots, 1e-9).expect("incremental equals batch");
    // Bars must stay strictly ascending: duplicates/older bars are rejected.
    assert!(!t.app.append_closed_bar(0, next));
}
