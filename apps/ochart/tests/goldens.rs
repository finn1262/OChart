//! Golden image tests rendered on the CPU reference rasterizer with the deterministic bitmap
//! font. Goldens live in `tests/goldens/`; regenerate intentionally with
//! `OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed image.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use std::sync::Arc;

use common::mocks::{DynamicHttpServer, MockWsServer, RecordingNotifier, WebhookServer, WsStep};
use common::{TestApp, TestRoot, no_live_venues};
use ochart::chart_settings::BackgroundMode;
use ochart::commands::{CMD_ALERTS, CMD_EXPORT, CMD_STUDIES_PANEL, study_add_command};
use ochart::ids;
use ochart::live_feed::AdapterProvider;
use ochart::state::{AppOptions, AppThemeKind, Dialog, LayoutMode, PaneFeedState, PaneLoadState};
use ochart::studies::StudyStatus;
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, DeribitAdapter, HyperliquidAdapter,
    KrakenAdapter, OkxAdapter, VenueAdapter,
};
use ochart_alerts::AlertLogKind;
use ochart_core::{ClosedBar, Timeframe};
use ochart_engine::DrawingTool;
use ochart_platform::{ImageCodec, ImageData, InputEvent, Key, Modifiers, MouseButton};
use ochart_platform_windows::WicCodec;
use ochart_render::{Color, RgbaImage};

const BARS: usize = 500;

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(format!("{name}.png"))
}

fn assert_golden(name: &str, image: &RgbaImage) {
    let path = golden_path(name);
    let mut codec = WicCodec::new();
    if std::env::var("OCHART_BLESS_GOLDENS").as_deref() == Ok("1") {
        let data = ImageData::new(image.width, image.height, image.pixels.clone())
            .expect("valid golden image data");
        let png = codec.encode_png(&data).expect("encode golden PNG");
        fs::create_dir_all(path.parent().expect("golden dir")).expect("create golden dir");
        fs::write(&path, &png).expect("write golden");
        return;
    }
    let bytes = fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden {}: {error}; regenerate with OCHART_BLESS_GOLDENS=1 and inspect",
            path.display()
        )
    });
    assert!(
        bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "{} is not a PNG",
        path.display()
    );
    let decoded = codec
        .decode_png(&bytes)
        .unwrap_or_else(|error| panic!("failed to decode golden {}: {error}", path.display()));
    assert_eq!(
        (decoded.width, decoded.height),
        (image.width, image.height),
        "golden {} dimensions differ",
        path.display()
    );
    if decoded.rgba != image.pixels {
        let index = decoded
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(image.pixels.as_chunks::<4>().0.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        let pixel = index as u32;
        panic!(
            "golden {} pixel mismatch at ({}, {}); regenerate with OCHART_BLESS_GOLDENS=1 and inspect the diff",
            path.display(),
            pixel % image.width,
            pixel / image.width
        );
    }
}

fn finish(t: &mut TestApp) {
    // Keep the status strip deterministic: a saved workspace after intentional setup edits.
    let _ = t.app.save_snapshot();
    t.wait_saved();
    t.frame();
    t.frame();
}

#[test]
fn golden_shell_dark() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.is_ready());
    finish(&mut t);
    assert_golden("shell_dark", &t.render());
}

#[test]
fn golden_shell_light() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::Light);
    finish(&mut t);
    assert!(t.semantics_text().contains("Autosave: Saved"));
    assert_golden("shell_light", &t.render());
}

#[test]
fn golden_shell_high_contrast() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::HighContrast);
    finish(&mut t);
    assert_golden("shell_high_contrast", &t.render());
}

#[test]
fn golden_command_palette() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.key_mods(Key::Char('k'), ochart_platform::Modifiers::NONE.with_ctrl());
    assert!(t.output().palette_open);
    t.type_text("theme");
    assert!(t.output().palette_open);
    assert_golden("command_palette", &t.render());
}

#[test]
fn golden_settings_modal() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.click_id(ids::top_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    assert_golden("settings_modal", &t.render());
}

#[test]
fn golden_import_dialog() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.click_id(ids::top_palette());
    t.type_text("import");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), "C:\\data\\btc_1m.csv");
    t.set_text_input(ids::import_dataset(), "btc_1m_2026_12");
    assert_golden("import_dialog", &t.render());
}

#[test]
fn golden_layout_four_panes() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_layout_mode(LayoutMode::FourGrid);
    t.wait_ready();
    finish(&mut t);
    assert_eq!(t.app.pane_bar_count(0), BARS);
    assert_eq!(t.app.pane_bar_count(3), BARS);
    assert_golden("layout_four_panes", &t.render());
}

#[test]
fn golden_pane_error_state() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app
        .set_pane_error(0, "Simulated error: DEMO venue history unavailable. Retry on the pane or pick another symbol.");
    t.frame();
    t.frame();
    assert!(t.semantics_text().contains("Couldn't load BTCUSD"));
    assert!(t.semantics_text().contains("Retry"));
    assert_golden("pane_error_state", &t.render());
}

#[test]
fn golden_drawing_tool_and_selection() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.32, rect.y + rect.h * 0.28);
    let p2 = (rect.x + rect.w * 0.62, rect.y + rect.h * 0.52);
    // Arm the Rectangle tool (ALL index 5) and place a drawing.
    t.click_id(ids::rail_tool(5));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.drawings.len(), 1);
    assert!(chart.selection.is_some());
    // Show the Trendline tool selected in the rail while the drawing keeps its handles.
    t.click_id(ids::rail_tool(1));
    t.frame();
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool.label(),
        "Trendline"
    );
    assert_golden("drawing_tool_and_selection", &t.render());
}

fn wait_studies_ready(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(25), |app| {
        let studies = app.app.pane_studies(0);
        !studies.is_empty()
            && studies
                .iter()
                .all(|study| study.status == StudyStatus::Ready)
    });
}

#[test]
fn golden_studies_pane_legend() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.run_command(&study_add_command("sma")));
    assert!(t.app.run_command(&study_add_command("rsi")));
    wait_studies_ready(&mut t);
    let plot = t
        .app
        .pane_chart(0)
        .unwrap()
        .plot_rect(0)
        .expect("plot rect");
    t.mouse_move(plot.x + plot.w * 0.62, plot.y + plot.h * 0.40);
    t.frame();
    assert!(t.app.legend_lines(0).len() == 2);
    assert!(t.semantics_text().contains("2 studies"));
    finish(&mut t);
    assert_golden("studies_pane_legend", &t.render());
}

#[test]
fn golden_study_settings_modal() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.run_command(&study_add_command("sma")));
    wait_studies_ready(&mut t);
    t.app.run_command(CMD_STUDIES_PANEL);
    assert_eq!(t.app.dialog(), Some(Dialog::Studies));
    t.click_id(ids::studies_row_settings(0));
    assert_eq!(t.app.dialog(), Some(Dialog::StudySettings));
    assert!(t.semantics_text().contains("Simple Moving Average"));
    finish(&mut t);
    assert_eq!(
        t.app.autosave_state(),
        &ochart::state::AutosaveState::Saved,
        "finish() persists the workspace so the status strip shows Saved"
    );
    assert_golden("study_settings_modal", &t.render());
}

#[test]
fn golden_drawing_fib_measure_handles() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.16, rect.y + rect.h * 0.16);
    let p2 = (rect.x + rect.w * 0.42, rect.y + rect.h * 0.46);
    let p3 = (rect.x + rect.w * 0.58, rect.y + rect.h * 0.62);
    let p4 = (rect.x + rect.w * 0.80, rect.y + rect.h * 0.82);
    // Fibonacci retracement (rail index 6).
    t.click_id(ids::rail_tool(6));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let fib_id = t.app.pane_chart(0).unwrap().drawings[0].id;
    // Measure (rail index 8).
    t.click_id(ids::rail_tool(8));
    t.click_at(p3.0, p3.1);
    t.click_at(p4.0, p4.1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    // Re-select the Fibonacci drawing so its handles are visible above the measure box.
    t.click_at((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.selection, Some(fib_id));
    assert_eq!(t.app.selected_drawings(), &[fib_id]);
    finish(&mut t);
    assert_golden("drawing_fib_measure_handles", &t.render());
}

#[test]
fn golden_drawing_context_menu() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.24, rect.y + rect.h * 0.22);
    let p2 = (rect.x + rect.w * 0.52, rect.y + rect.h * 0.44);
    t.click_id(ids::rail_tool(5));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let (id, center) = {
        let chart = t.app.pane_chart(0).unwrap();
        let drawing = chart.drawings.first().expect("rectangle").clone();
        let first = chart
            .data_to_pixel(0, drawing.anchors[0].time, drawing.anchors[0].price)
            .expect("anchor 0");
        let second = chart
            .data_to_pixel(0, drawing.anchors[1].time, drawing.anchors[1].price)
            .expect("anchor 1");
        (
            drawing.id,
            ((first.x + second.x) * 0.5, (first.y + second.y) * 0.5),
        )
    };
    finish(&mut t);
    t.mouse_move(center.0, center.1);
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Right,
        x: center.0,
        y: center.1,
        modifiers: Modifiers::NONE,
    });
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Right,
        x: center.0,
        y: center.1,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.frame();
    assert!(t.node(ids::chart_context_menu().child("popup")).is_some());
    assert_eq!(t.app.selected_drawings(), &[id]);
    assert_golden("drawing_context_menu", &t.render());
}

#[test]
fn golden_drawing_properties_dialog() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let c1 = (rect.x + rect.w * 0.32, rect.y + rect.h * 0.28);
    let c2 = (rect.x + rect.w * 0.46, rect.y + rect.h * 0.44);
    t.click_id(ids::rail_tool(9));
    t.click_at(c1.0, c1.1);
    t.click_at(c2.0, c2.1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    finish(&mut t);
    t.key(Key::F3);
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    t.frame();
    t.set_text_input(ids::drawing_prop_color(), "#EF4444");
    t.set_text_input(ids::drawing_prop_opacity(), "75");
    t.set_text_input(ids::drawing_prop_width(), "2.5");
    t.choose_dropdown(ids::drawing_prop_line_style(), 1);
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::DrawingProperties));
    assert_golden("drawing_properties_dialog", &t.render());
}

#[test]
fn golden_drawing_favourites_toolbar_and_new_tools() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p = |fx: f32, fy: f32| (rect.x + rect.w * fx, rect.y + rect.h * fy);

    let c1 = p(0.36, 0.22);
    let c2 = p(0.48, 0.38);
    t.click_id(ids::rail_tool(9));
    t.click_at(c1.0, c1.1);
    t.click_at(c2.0, c2.1);

    t.click_id(ids::rail_tool(10));
    for (fx, fy) in [(0.52, 0.20), (0.58, 0.30), (0.64, 0.22)] {
        let point = p(fx, fy);
        t.click_at(point.0, point.1);
    }
    t.key(Key::Enter);

    t.click_id(ids::rail_tool(11));
    t.drag(p(0.36, 0.52), p(0.52, 0.60), Modifiers::NONE);

    t.click_id(ids::rail_tool(12));
    let le = p(0.56, 0.48);
    let lt = p(0.68, 0.58);
    t.click_at(le.0, le.1);
    t.click_at(lt.0, lt.1);

    t.click_id(ids::rail_tool(13));
    let se = p(0.72, 0.50);
    let st = p(0.84, 0.40);
    t.click_at(se.0, se.1);
    t.click_at(st.0, st.1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 5);
    finish(&mut t);
    // Arm the first favourite (Trendline) so the floating toolbar shows its active accent.
    t.click_id(ids::drawing_toolbar_tool(0));
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool,
        DrawingTool::Trendline
    );
    t.frame();
    assert_golden("drawing_favourites_toolbar", &t.render());
}

#[test]
fn golden_export_dialog() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.run_command(CMD_EXPORT);
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("PNG image (active pane)"), "{text}");
    assert!(text.contains("Workspace JSON import"), "{text}");
    assert_golden("export_dialog", &t.render());
}

fn launch_with_options(options: AppOptions) -> TestApp {
    let app = ochart::app::App::open(no_live_venues(options)).expect("open headless app");
    let mut harness = TestApp::from_app(app, 1440, 900, 1.0);
    harness.wait_ready();
    harness
}

fn golden_options(root: &TestRoot, notifier: &RecordingNotifier) -> AppOptions {
    AppOptions::headless(root.path())
        .with_demo_bars(BARS)
        .with_notifier(Box::new(notifier.clone()))
}

fn append_rule_bars(t: &mut TestApp, closes: &[f64]) {
    let chart = t.app.pane_chart(0).expect("chart");
    let last = chart.panes[0].series.bars.last().expect("last bar");
    let mut time = last.time();
    for &close in closes {
        time += 60_000;
        let bar = ClosedBar::new(time, close, close + 0.5, close - 0.5, close, 10.0).expect("bar");
        assert!(t.app.append_closed_bar(0, bar));
    }
    t.frame();
}

#[test]
fn golden_alerts_editor() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch_with_options(golden_options(&root, &notifier));
    t.click_id(ids::top_alerts());
    t.click_id(ids::alerts_new());
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    t.set_text_input(ids::alert_editor_level(), "2500");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://alerts.example.com/hook",
    );
    let text = t.semantics_text();
    assert!(text.contains("New alert rule"), "{text}");
    assert!(text.contains("DPAPI"));
    finish(&mut t);
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert_golden("alerts_editor", &t.render());
}

#[test]
fn golden_alerts_history() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let server = WebhookServer::start(&[200]);
    let options = golden_options(&root, &notifier).with_webhook_options(
        ochart::alerts_ui::AlertWebhookOptions {
            backoff_base_ms: 10,
            max_attempts: 2,
            timeout_ms: 5_000,
        },
    );
    let mut t = launch_with_options(options);
    t.app.set_local_webhook_opt_in(true);
    t.click_id(ids::top_alerts());
    t.click_id(ids::alerts_new());
    t.set_text_input(ids::alert_editor_level(), "120");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "golden-secret");
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    // Webhook validation + DPAPI storage run asynchronously on ochart-alert-save; wait for the
    // rule's webhook to be enabled before triggering so the delivery is not blocked as pending.
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.alert_webhook_state("rule-1")
            == Some(&ochart::alerts_ui::WebhookValidationState::Valid)
    });
    t.frame();
    t.click_id(ids::alerts_close());
    t.frame();
    append_rule_bars(&mut t, &[100.0]);
    append_rule_bars(&mut t, &[130.0]);
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
    });
    t.app.run_command(CMD_ALERTS);
    t.frame();
    t.click_id(ids::alerts_tabs().child("tab#1"));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Triggered"), "{text}");
    assert!(text.contains("delivered (HTTP 200)"), "{text}");
    assert!(!text.contains("golden-secret"));
    assert!(!text.contains(&server.url));
    finish(&mut t);
    assert_golden("alerts_history", &t.render());
}

#[test]
fn golden_notification_center() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch_with_options(golden_options(&root, &notifier));
    t.click_id(ids::top_alerts());
    t.click_id(ids::alerts_new());
    t.set_text_input(ids::alert_editor_level(), "120");
    t.click_id(ids::alert_editor_save());
    t.frame();
    t.click_id(ids::alerts_close());
    t.frame();
    append_rule_bars(&mut t, &[100.0, 130.0, 100.0, 130.0]);
    assert_eq!(t.app.alert_notifications().len(), 2);
    t.click_id(ids::top_notifications());
    t.frame();
    let text = t.semantics_text();
    assert!(
        text.contains("Read | Alert: DEMO:BTCUSD 1m crosses above 120.00"),
        "{text}"
    );
    assert!(text.contains("close 130 crossed above 120"), "{text}");
    finish(&mut t);
    assert_golden("notification_center", &t.render());
}

#[test]
fn golden_replay_active() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let options = golden_options(&root, &notifier).with_replay_base_interval_ms(1_000);
    let mut t = launch_with_options(options);
    assert!(t.app.run_command(&study_add_command("sma")));
    t.wait_until(Duration::from_secs(25), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Ready)
    });
    t.click_id(ids::top_replay());
    t.click_id(ids::replay_start_begin());
    t.frame();
    t.click_id(ids::replay_play_pause());
    t.frame();
    t.advance_ms(5_000);
    t.frame();
    assert_eq!(t.app.replay_cursor().revealed, 6);
    assert!(t.app.replay_playing());
    t.wait_until(Duration::from_secs(25), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .all(|study| study.status == StudyStatus::Ready)
    });
    let text = t.semantics_text();
    assert!(text.contains("REPLAY"));
    assert!(text.contains("Bar 6 / 500"));
    // Clear button focus (a focused control keeps its tooltip open) and park the pointer on a
    // neutral spot so no tooltip covers the chart legend.
    let chart_rect = t.app.pane_chart_rect(0).expect("chart rect");
    t.click_at(
        chart_rect.x + chart_rect.w * 0.5,
        chart_rect.y + chart_rect.h * 0.5,
    );
    t.mouse_move(8.0, 860.0);
    t.frame();
    t.frame();
    assert_eq!(t.app.focused_widget(), None);
    finish(&mut t);
    assert_eq!(t.app.replay_cursor().revealed, 6);
    assert_golden("replay_active", &t.render());
}

struct NoAdapters;

impl AdapterProvider for NoAdapters {
    fn adapter(&self, _venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        None
    }
}

#[test]
fn golden_live_feed_error_state() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let options = golden_options(&root, &notifier).with_adapter_provider(Arc::new(NoAdapters));
    let mut t = launch_with_options(options);
    t.app.set_pane_venue("OKX");
    t.frame();
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("OKX"));
    assert_eq!(t.app.feed_state(), ochart::state::FeedState::Offline);
    let text = t.semantics_text();
    assert!(text.contains("Couldn't load"), "{text}");
    assert!(
        text.contains("Venue OKX adapter is not available."),
        "{text}"
    );
    assert!(text.contains("OFFLINE"), "{text}");
    finish(&mut t);
    assert_golden("live_feed_error_state", &t.render());
}

fn open_chart_settings_tab(t: &mut TestApp, tab: ochart::chart_settings::ChartSettingsTab) {
    t.click_id(ids::top_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    if tab != ochart::chart_settings::ChartSettingsTab::Symbol {
        t.click_id(ids::chart_settings_tabs().child(&format!("tab#{}", tab.index())));
    }
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    assert_eq!(t.app.chart_settings_tab(), Some(tab));
}

#[test]
fn golden_chart_settings_modal() {
    // Default open state: Symbol tab with the six candle colours and part switches.
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_chart_settings_tab(&mut t, ochart::chart_settings::ChartSettingsTab::Symbol);
    let text = t.semantics_text();
    assert!(
        text.contains("Candles")
            && text.contains("Candle wick down")
            && text.contains("Reset defaults"),
        "{text}"
    );
    assert_golden("chart_settings_modal", &t.render());
}

#[test]
fn golden_chart_settings_status_line_tab() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_chart_settings_tab(&mut t, ochart::chart_settings::ChartSettingsTab::StatusLine);
    let text = t.semantics_text();
    assert!(
        text.contains("Status line")
            && text.contains("Display timezone")
            && text.contains("Show status line OHLC and change"),
        "{text}"
    );
    assert_golden("chart_settings_status_line", &t.render());
}

#[test]
fn golden_chart_settings_scales_lines_tab() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_chart_settings_tab(
        &mut t,
        ochart::chart_settings::ChartSettingsTab::ScalesAndLines,
    );
    let text = t.semantics_text();
    assert!(
        text.contains("Show price scale")
            && text.contains("Show countdown")
            && text.contains("Crosshair colour"),
        "{text}"
    );
    assert_golden("chart_settings_scales_lines", &t.render());
}

#[test]
fn golden_chart_settings_canvas_tab() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_chart_settings_tab(&mut t, ochart::chart_settings::ChartSettingsTab::Canvas);
    let text = t.semantics_text();
    assert!(
        text.contains("Background mode")
            && text.contains("Show watermark")
            && text.contains("Watermark text"),
        "{text}"
    );
    assert_golden("chart_settings_canvas", &t.render());
}

#[test]
fn golden_chart_settings_colour_picker() {
    // Colour picker opened from the Canvas tab's Grid row: preset swatch grid, current colour,
    // validated hex field and opacity control over the dialog.
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    open_chart_settings_tab(&mut t, ochart::chart_settings::ChartSettingsTab::Canvas);
    t.click_id(ids::chart_color_button("grid"));
    t.frame();
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    assert!(t.app.chart_picker().is_some());
    let text = t.semantics_text();
    assert!(
        text.contains("Colour: Grid colour")
            && text.contains("Presets")
            && text.contains("Use theme default"),
        "{text}"
    );
    assert_golden("chart_settings_picker", &t.render());
}

#[test]
fn golden_custom_chart_style_with_countdown_watermark_and_status() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.update_chart_settings(|chart| {
        chart.background_mode = BackgroundMode::Gradient;
        chart.gradient_top = Some(Color::rgb(0x1A, 0x27, 0x3A));
        chart.gradient_bottom = Some(Color::rgb(0x08, 0x0C, 0x12));
        chart.candle_body_up = Some(Color::rgb(0x1B, 0x3A, 0x6B));
        chart.candle_body_down = Some(Color::rgb(0x5A, 0x1F, 0x2A));
        chart.candle_border_up = Some(Color::rgb(0x7C, 0xC4, 0xFF));
        chart.candle_border_down = Some(Color::rgb(0xFF, 0x8A, 0x9B));
        chart.wick_up = Some(Color::rgb(0x9A, 0xD8, 0xFF));
        chart.wick_down = Some(Color::rgb(0xFF, 0xB3, 0xBF));
        chart.grid_color = Some(Color::rgb(0x2A, 0x3B, 0x52));
        chart.crosshair_color = Some(Color::rgb(0x9F, 0xB4, 0xD0));
        chart.axis_text_color = Some(Color::rgb(0xD0, 0xD8, 0xE2));
        chart.price_line_color = Some(Color::rgb(0xFF, 0xC8, 0x57));
        chart.show_watermark = true;
        chart.watermark_text = String::from("OCHART PRO");
        chart.watermark_color = Some(Color::rgba(0x8F, 0xB8, 0xE8, 0x48));
    });
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert!(chart.theme.pane_gradient.is_some());
    assert!(chart.watermark.is_some());
    assert!(chart.countdown.is_some());
    finish(&mut t);
    let text = t.semantics_text();
    assert!(text.contains("O "), "{text}");
    assert_golden("custom_chart_style", &t.render());
}

#[test]
fn golden_layout_1024x640() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_viewport(1024, 640, 1.0);
    t.mouse_move(8.0, 620.0);
    t.frame();
    t.frame();
    finish(&mut t);
    assert_eq!(t.output().size, (1024, 640));
    let image = t.render();
    assert_eq!((image.width, image.height), (1024, 640));
    assert_golden("layout_1024x640", &image);
}

struct GoldenSearchProvider {
    rest: String,
}

impl AdapterProvider for GoldenSearchProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        let rest = self.rest.as_str();
        let ws = "ws://127.0.0.1:1";
        match venue.trim().to_ascii_uppercase().as_str() {
            "BINANCE" => BinanceAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "BYBIT" => BybitAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "OKX" => OkxAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "COINBASE" => CoinbaseAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "KRAKEN" => KrakenAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "HYPERLIQUID" => HyperliquidAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            "DERIBIT" => DeribitAdapter::with_endpoints(rest, ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>),
            _ => None,
        }
    }
}

#[test]
fn golden_symbol_search_popup() {
    // Seven minimal synthetic provider-shaped instrument lists (one page each) so the popup
    // golden shows every source badge, market badge and the same ticker across venues.
    const BINANCE: &str = r#"{"symbols":[
        {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true},
        {"symbol":"ETHUSDT","status":"TRADING","baseAsset":"ETH","quoteAsset":"USDT","isSpotTradingAllowed":true},
        {"symbol":"XAAAUSDT","status":"TRADING","baseAsset":"XAAA","quoteAsset":"USDT","isSpotTradingAllowed":true},
        {"symbol":"XBBBUSDT","status":"TRADING","baseAsset":"XBBB","quoteAsset":"USDT","isSpotTradingAllowed":true},
        {"symbol":"XDDDBTC","status":"TRADING","baseAsset":"XDDD","quoteAsset":"BTC","isSpotTradingAllowed":true}
    ]}"#;
    const BYBIT: &str = r#"{"retCode":0,"retMsg":"OK","result":{"category":"spot","list":[
        {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"},
        {"symbol":"ETHUSDT","baseCoin":"ETH","quoteCoin":"USDT","status":"Trading"},
        {"symbol":"XAAAUSDT","baseCoin":"XAAA","quoteCoin":"USDT","status":"Trading"},
        {"symbol":"PEPEUSDT","baseCoin":"PEPE","quoteCoin":"USDT","status":"Trading"}
    ]}}"#;
    const OKX: &str = r#"{"code":"0","msg":"","data":[
        {"instId":"BTC-USDT","baseCcy":"BTC","quoteCcy":"USDT","state":"live"},
        {"instId":"ETH-USDT","baseCcy":"ETH","quoteCcy":"USDT","state":"live"},
        {"instId":"XAAA-USDT","baseCcy":"XAAA","quoteCcy":"USDT","state":"live"}
    ]}"#;
    const COINBASE: &str = r#"{"products":[
        {"product_id":"BTC-USD","base_currency_id":"BTC","quote_currency_id":"USD","status":"online","trading_disabled":false},
        {"product_id":"ETH-USD","base_currency_id":"ETH","quote_currency_id":"USD","status":"online","trading_disabled":false},
        {"product_id":"XAAA-USDC","base_currency_id":"XAAA","quote_currency_id":"USDC","status":"online","trading_disabled":false}
    ],"pagination":{}}"#;
    const KRAKEN: &str = r#"{"error":[],"result":{
        "XXBTZUSD":{"altname":"XBTUSD","wsname":"XBT/USD","status":"online"},
        "XETHZUSD":{"altname":"ETHUSD","wsname":"ETH/USD","status":"online"}
    }}"#;
    const HYPERLIQUID: &str = r#"{"universe":[{"name":"BTC"},{"name":"ETH"},{"name":"XAAA"}]}"#;
    const DERIBIT: &str = r#"{"jsonrpc":"2.0","result":[
        {"instrument_name":"BTC-PERPETUAL","kind":"future","state":"open","is_active":true},
        {"instrument_name":"ETH-PERPETUAL","kind":"future","state":"open","is_active":true},
        {"instrument_name":"BTC-1JAN28","kind":"future","state":"open","is_active":true},
        {"instrument_name":"XAAA_USDC-PERPETUAL","kind":"future","state":"open","is_active":true}
    ]}"#;
    let server = common::mocks::DynamicHttpServer::start(|path| {
        let body = if path.starts_with("/api/v3/exchangeInfo") {
            BINANCE
        } else if path.starts_with("/v5/market/instruments-info") {
            BYBIT
        } else if path.starts_with("/api/v5/public/instruments") {
            OKX
        } else if path.starts_with("/api/v3/brokerage/market/products") {
            COINBASE
        } else if path.starts_with("/0/public/AssetPairs") {
            KRAKEN
        } else if path == "/info" {
            HYPERLIQUID
        } else if path.starts_with("/api/v2/public/get_instruments") {
            DERIBIT
        } else {
            return (404, Vec::new(), String::from("{}"));
        };
        (200, Vec::new(), body.to_owned())
    });
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let options =
        golden_options(&root, &notifier).with_adapter_provider(Arc::new(GoldenSearchProvider {
            rest: server.base_url.clone(),
        }));
    let mut t = launch_with_options(options);
    t.wait_until(Duration::from_secs(12), |t| {
        t.app.venue_catalog().iter().all(|info| {
            t.app.symbol_catalog(&info.code).is_some_and(|catalog| {
                *catalog.status() == ochart::symbol_catalog::CatalogStatus::Ready
                    && catalog.source() == ochart::symbol_catalog::CatalogSource::Live
            })
        })
    });
    t.frame();
    t.click_id(ids::top_ticker());
    t.frame();
    t.click_id(ids::symbol_search_clear());
    t.frame();
    t.set_text_input(ids::symbol_search_input(), "btc");
    t.frame();
    t.frame();
    let hits: Vec<_> = t
        .app
        .symbol_search_rows()
        .iter()
        .flat_map(|row| match row {
            ochart::symbol_search::SearchRow::Hit(hit) => vec![hit.as_ref()],
            ochart::symbol_search::SearchRow::Group { hits, .. } => hits.iter().collect(),
        })
        .collect();
    assert_eq!(hits.len(), 9);
    let text = t.semantics_text();
    for needle in [
        "All sources",
        "All types",
        "All exchanges",
        "Crypto",
        "Clear",
        "Spot",
        "Perp",
        "Future",
    ] {
        assert!(text.contains(needle), "missing {needle}: {text}");
    }
    let paint = t
        .output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            ochart_render::DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    for needle in [
        "Binance",
        "Coinbase",
        "Kraken",
        "Hyperliquid",
        "Deribit",
        "BTC",
        "USDT",
        "+2",
    ] {
        assert!(paint.contains(needle), "missing painted {needle}: {paint}");
    }
    assert_golden("symbol_search_popup", &t.render());
}

struct GoldenTickProvider {
    rest: String,
    ws: String,
}

impl AdapterProvider for GoldenTickProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        if venue.eq_ignore_ascii_case("BINANCE") {
            BinanceAdapter::with_endpoints(&self.rest, &self.ws)
                .ok()
                .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>)
        } else {
            None
        }
    }
}

/// Launches an app whose active pane is a live BINANCE 10T tick pane backfilled with 25
/// synthetic trades (two closed 10-trade bars and a 5-trade forming bar).
fn launch_tick_golden(root: &TestRoot) -> (TestApp, DynamicHttpServer, MockWsServer) {
    const BASE: i64 = 1_767_225_600_000;
    let server = DynamicHttpServer::start(move |path| {
        if path.starts_with("/api/v3/aggTrades") {
            if path.contains("endTime=") {
                return (200, Vec::new(), String::from("[]"));
            }
            let rows: Vec<String> = (16u64..=40)
                .map(|id| {
                    let time = BASE + (id as i64 - 1) * 1_000;
                    let price = 100.0 + id as f64 * 0.25;
                    format!(
                        r#"{{"a":{id},"p":"{price:.2}","q":"1.00","f":{id},"l":{id},"T":{time},"m":{}}}"#,
                        id % 2 == 0
                    )
                })
                .collect();
            return (200, Vec::new(), format!("[{}]", rows.join(",")));
        }
        if path.starts_with("/api/v3/exchangeInfo") {
            return (
                200,
                Vec::new(),
                String::from(
                    r#"{"symbols":[{"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true}]}"#,
                ),
            );
        }
        if path.starts_with("/api/v3/time") {
            return (200, Vec::new(), format!(r#"{{"serverTime":{BASE}}}"#));
        }
        (200, Vec::new(), String::from("{}"))
    });
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(3000)]]);
    let notifier = RecordingNotifier::new();
    let options =
        golden_options(root, &notifier).with_adapter_provider(Arc::new(GoldenTickProvider {
            rest: server.base_url.clone(),
            ws: ws.url.clone(),
        }));
    let mut t = launch_with_options(options);
    t.app.set_pane_venue("BINANCE");
    t.frame();
    t.choose_timeframe(Timeframe::Ticks(10));
    t.frame();
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_tick_history_start_ms(0) == Some(BASE + 15_000)
            && t.app.pane_tick_forming_trades(0) == 5
            && t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });
    t.frame();
    t.frame();
    (t, server, ws)
}

#[test]
fn golden_tick_pane_history_start_marker() {
    let root = TestRoot::new();
    let (mut t, _server, _ws) = launch_tick_golden(&root);
    let text = t.semantics_text();
    assert!(text.contains("Tick 5/10"), "{text}");
    assert!(text.contains("2026-01-01 00:00 UTC"), "{text}");
    let marker = t.app.pane_history_start(0).expect("marker");
    assert_eq!(marker.label, "History begins");
    assert!(t.app.pane_forming(0).is_some());
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    finish(&mut t);
    assert_golden("tick_pane_history_start_marker", &t.render());
}

#[test]
fn golden_timeframe_menu_tick_entries() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.click_id(ids::top_timeframe());
    t.frame();
    let text = t.semantics_text();
    for label in [
        "Search or add: 5m, 2h, 1D",
        "Edit list",
        "SECONDS",
        "MINUTES",
        "HOURS",
        "DAYS",
        "TICKS",
        "RANGES",
        "1T",
        "10T",
        "100T",
        "1000T",
        "1R",
        "1000R",
    ] {
        assert!(text.contains(label), "missing {label}: {text}");
    }
    let rows = t.app.timeframe_menu_rows();
    for timeframe in [
        Timeframe::Seconds(1),
        Timeframe::Ticks(10),
        Timeframe::Ranges(10),
    ] {
        let index = rows
            .iter()
            .position(|row| row.timeframe == timeframe)
            .expect("menu row");
        assert!(!rows[index].enabled);
        let node = t.ensure_node(ids::tf_row(index));
        assert!(node.state.contains(ochart_ui::StateFlags::DISABLED));
    }
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    finish(&mut t);
    assert_golden("timeframe_menu_tick_entries", &t.render());
}

#[test]
fn golden_timeframe_menu_custom_entry() {
    let root = TestRoot::new();
    let (mut t, _server, _ws) = launch_tick_golden(&root);
    t.click_id(ids::top_timeframe());
    t.frame();
    t.set_text_input(ids::tf_search_input(), "7T");
    t.frame();
    assert_eq!(t.app.timeframe_search_draft(), "7T");
    assert!(t.app.timeframe_search_error().is_none());
    let text = t.semantics_text();
    assert!(text.contains("Search or add: 5m, 2h, 1D"), "{text}");
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    finish(&mut t);
    assert_golden("timeframe_menu_custom_entry", &t.render());
}

#[test]
fn golden_price_axis_a_and_l_controls() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let price_axis = t.app.pane_chart(0).unwrap().layout().plots[0].price_axis;
    // Drag the price axis to freeze auto-scale, then toggle L so both badge states are visible.
    let x = price_axis.x + price_axis.w * 0.5;
    let y = price_axis.y + price_axis.h * 0.5;
    t.events.push(InputEvent::MouseDown {
        button: MouseButton::Left,
        x,
        y,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    t.mouse_move_frame(x, y - 30.0);
    t.events.push(InputEvent::MouseUp {
        button: MouseButton::Left,
        x,
        y: y - 30.0,
        modifiers: Modifiers::NONE,
    });
    t.frame();
    let rects = t.app.pane_chart(0).unwrap().price_axis_control_rects();
    assert_eq!(rects.len(), 2);
    let l = rects[1].0;
    t.click_at(l.x + l.w * 0.5, l.y + l.h * 0.5);
    assert!(t.app.pane_chart(0).unwrap().panes[0].price_scale.log);
    assert!(!t.app.pane_chart(0).unwrap().panes[0].price_scale.auto);
    let _ = rect;
    // No `finish` here: its "Workspace saved" toast covers the bottom-right price axis.
    t.mouse_move(8.0, 880.0);
    t.frame();
    t.frame();
    assert_golden("price_axis_a_and_l_controls", &t.render());
}

#[test]
fn goldens_exist_and_are_decodable_png() {
    // Non-bless runs must still see every committed golden on disk.
    for name in [
        "shell_dark",
        "shell_light",
        "shell_high_contrast",
        "command_palette",
        "settings_modal",
        "import_dialog",
        "layout_four_panes",
        "pane_error_state",
        "drawing_tool_and_selection",
        "studies_pane_legend",
        "study_settings_modal",
        "drawing_fib_measure_handles",
        "drawing_context_menu",
        "export_dialog",
        "alerts_editor",
        "alerts_history",
        "notification_center",
        "replay_active",
        "live_feed_error_state",
        "chart_settings_modal",
        "chart_settings_status_line",
        "chart_settings_scales_lines",
        "chart_settings_canvas",
        "chart_settings_picker",
        "custom_chart_style",
        "layout_1024x640",
        "tick_pane_history_start_marker",
        "timeframe_menu_tick_entries",
        "timeframe_menu_custom_entry",
        "price_axis_a_and_l_controls",
    ] {
        let path = golden_path(name);
        if std::env::var("OCHART_BLESS_GOLDENS").as_deref() == Ok("1") {
            continue;
        }
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(
            bytes.starts_with(&[0x89, b'P', b'N', b'G']),
            "{name} is a PNG"
        );
        assert!(bytes.len() > 10_000, "{name} has real content");
    }
}
