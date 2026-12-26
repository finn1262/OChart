//! Headless integration tests for issue #58: chart settings dialog (all fields, hex validation,
//! instant apply, persistence, reset), candle-close countdown on every timeframe with source
//! clock offset / rollover / fallback states, bottom status strip OHLC + change and the
//! TradingView-style shell layout (top toolbar, left drawing rail, right watchlist).

mod common;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::mocks::{
    DynamicHttpServer, MockWsServer, RecordingNotifier, WsStep, binance_kline_history,
    binance_ws_kline,
};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::chart_settings::{BackgroundMode, ChartColorField, ChartSettings, format_hex_color};
use ochart::commands::{CMD_CHART_SETTINGS, study_add_command};
use ochart::ids;
use ochart::live_feed::{AdapterProvider, LiveFeedOptions};
use ochart::probe::BlockingProbe;
use ochart::source_clock::countdown_remaining_ms;
use ochart::state::{
    AppOptions, DEMO_END_TIME_MS, Dialog, ImportPhase, PaneFeedState, PaneLoadState,
};
use ochart::studies::StudyStatus;
use ochart_adapters::{BinanceAdapter, VenueAdapter};
use ochart_core::Timeframe;
use ochart_core::format::{decimals_for_range, format_price};
use ochart_engine::{Chart, price_ticks};
use ochart_platform::uia::{UiaAction, UiaActionRequest};
use ochart_platform::{Key, Modifiers};
use ochart_render::{Color, DisplayItem, Rect};
use ochart_ui::SemanticsNode;

const MINUTE: i64 = 60_000;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn floor_minute(ms: i64) -> i64 {
    ms - ms.rem_euclid(MINUTE)
}

fn history_rows(base: i64, count: usize) -> Vec<(i64, f64, f64, f64, f64, f64)> {
    (0..count)
        .map(|index| {
            let close = 100.0 + index as f64;
            (
                base + index as i64 * MINUTE,
                close,
                close + 1.0,
                close - 1.0,
                close,
                10.0,
            )
        })
        .collect()
}

// ----- display-list helpers -------------------------------------------------------------

fn chart_texts(chart: &Chart) -> Vec<String> {
    chart
        .build_display_list()
        .items
        .into_iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn chart_has_text(chart: &Chart, needle: &str) -> bool {
    chart_texts(chart).iter().any(|text| text == needle)
}

fn chart_has_fill(chart: &Chart, color: Color) -> bool {
    chart
        .build_display_list()
        .items
        .iter()
        .any(|item| matches!(item, DisplayItem::Rect { fill: Some(fill), .. } if *fill == color))
}

fn chart_has_line(chart: &Chart, color: Color) -> bool {
    chart
        .build_display_list()
        .items
        .iter()
        .any(|item| matches!(item, DisplayItem::Line { color: c, .. } if *c == color))
}

fn tag_rects(chart: &Chart) -> Vec<(Rect, Option<Color>)> {
    chart
        .build_display_list()
        .items
        .into_iter()
        .filter_map(|item| match item {
            DisplayItem::Rect {
                rect,
                radius,
                fill,
                border,
            } if radius > 0.0 && border.is_none() => Some((rect, fill)),
            _ => None,
        })
        .collect()
}

fn semantics_names(node: &SemanticsNode, out: &mut Vec<String>) {
    if !node.name.is_empty() {
        out.push(node.name.clone());
    }
    for child in &node.children {
        semantics_names(child, out);
    }
}

fn collect_leaves(node: &SemanticsNode, out: &mut Vec<SemanticsNode>) {
    if node.children.is_empty() {
        if node.bounds.w > 0.0 && node.bounds.h > 0.0 {
            out.push(node.clone());
        }
        return;
    }
    for child in &node.children {
        collect_leaves(child, out);
    }
}

fn status_strip_text(t: &mut TestApp) -> String {
    let node = t.ensure_node(ids::status_bar());
    let mut names = Vec::new();
    semantics_names(&node, &mut names);
    names.join("\n")
}

// ----- OHLC helpers ---------------------------------------------------------------------

fn pane_decimals_series(chart: &Chart) -> u32 {
    let bars = &chart.panes[0].series.bars;
    let start = bars.len().saturating_sub(120);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in &bars[start..] {
        low = low.min(bar.low());
        high = high.max(bar.high());
    }
    if low.is_finite() && high.is_finite() {
        decimals_for_range(low, high)
    } else {
        2
    }
}

fn node_text(t: &mut TestApp, widget: ochart_ui::Id) -> String {
    let node = t.ensure_node(widget);
    let mut names = Vec::new();
    semantics_names(&node, &mut names);
    names.join("\n")
}

fn expected_ohlc(open: f64, high: f64, low: f64, close: f64, decimals: u32) -> String {
    let delta = close - open;
    let factor = 10f64.powi(decimals as i32);
    let rounded = (delta * factor).round() / factor;
    let signed = if rounded >= 0.0 {
        format!("+{}", format_price(rounded, decimals))
    } else {
        format_price(rounded, decimals)
    };
    if open != 0.0 && open.is_finite() && delta.is_finite() {
        let value = delta / open * 100.0;
        let value = if value.abs() < 0.005 { 0.0 } else { value };
        let percent = if value >= 0.0 {
            format!("+{value:.2}%")
        } else {
            format!("{value:.2}%")
        };
        format!(
            "O {} H {} L {} C {} {} ({})",
            format_price(open, decimals),
            format_price(high, decimals),
            format_price(low, decimals),
            format_price(close, decimals),
            signed,
            percent
        )
    } else {
        format!(
            "O {} H {} L {} C {} {}",
            format_price(open, decimals),
            format_price(high, decimals),
            format_price(low, decimals),
            format_price(close, decimals),
            signed
        )
    }
}

// ----- live mock helpers ----------------------------------------------------------------

struct BinanceMockProvider {
    rest: String,
    ws: String,
}

impl AdapterProvider for BinanceMockProvider {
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

fn live_options(stale_after_ms: i64) -> LiveFeedOptions {
    LiveFeedOptions {
        stale_after_ms,
        delayed_after_ms: 1_000_000_000_000,
        backoff_base_ms: 20,
        backoff_max_ms: 100,
        max_attempts: 2,
        connect_timeout_ms: 2_000,
        keepalive_override_ms: None,
    }
}

fn launch_live(
    root: &TestRoot,
    provider: BinanceMockProvider,
    options: LiveFeedOptions,
) -> TestApp {
    launch_live_with_probe(root, provider, options, Arc::new(BlockingProbe::new()))
}

fn launch_live_with_probe(
    root: &TestRoot,
    provider: BinanceMockProvider,
    options: LiveFeedOptions,
    probe: Arc<BlockingProbe>,
) -> TestApp {
    let app_options = AppOptions::headless(root.path())
        .with_demo_bars(20)
        .with_adapter_provider(Arc::new(provider))
        .with_live_feed_options(options)
        .with_work_hook(probe)
        .with_notifier(Box::new(RecordingNotifier::new()));
    let app = ochart::app::App::open(app_options).expect("open live test app");
    let mut harness = TestApp::from_app(app, 1440, 900, 1.0);
    harness.wait_ready();
    harness
}

fn wait_for(t: &mut TestApp, timeout: Duration, mut predicate: impl FnMut(&TestApp) -> bool) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        t.frame();
        if predicate(t) {
            t.frame();
            return;
        }
        if std::time::Instant::now() > deadline {
            panic!(
                "condition not met: dialog={:?} load={:?} feed={:?} clock_synced={} clock_error={:?} bars={} forming={:?} countdown={:?}",
                t.app.dialog(),
                t.app.pane_load_state(0),
                t.app.pane_feed_state(0),
                t.app.source_clock_synced("BINANCE"),
                t.app.source_clock_error("BINANCE").map(str::to_owned),
                t.app.pane_bar_count(0),
                t.app.pane_forming(0).map(|bar| bar.close()),
                t.app.pane_countdown_ms(0),
            );
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Standard Binance-shaped dynamic endpoint: `/api/v3/time` answers `real_now + offset`,
/// `/api/v3/exchangeInfo` answers a one-symbol catalog and kline paths answer `klines_body`.
fn binance_dynamic_server(klines_body: String, offset_ms: i64) -> DynamicHttpServer {
    DynamicHttpServer::start(move |path| {
        if path.starts_with("/api/v3/time") {
            let server_ms = ochart::source_clock::local_unix_ms() + offset_ms;
            (200, Vec::new(), format!("{{\"serverTime\":{server_ms}}}"))
        } else if path.starts_with("/api/v3/exchangeInfo") {
            (
                200,
                Vec::new(),
                String::from(
                    "{\"symbols\":[{\"symbol\":\"BTCUSDT\",\"status\":\"TRADING\",\"baseAsset\":\"BTC\",\"quoteAsset\":\"USDT\",\"isSpotTradingAllowed\":true}]}",
                ),
            )
        } else if path.contains("klines") {
            (200, Vec::new(), klines_body.clone())
        } else {
            (404, Vec::new(), String::from("{}"))
        }
    })
}

// ----- tests: dialog, instant apply, persistence, reset ---------------------------------

#[test]
fn chart_settings_dialog_covers_every_field_and_entries() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);

    let button = t.ensure_node(ids::top_chart_settings());
    assert_eq!(button.name, "Chart settings");
    assert_eq!(button.role, ochart_ui::Role::Button);
    t.click_id(ids::top_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    // Post-layout initial focus is the Show grid toggle (a non-input control), so the first
    // Escape closes the dialog instead of reverting a text field.
    assert_eq!(
        t.app.focused_widget(),
        Some(ids::chart_settings_grid()),
        "Chart settings must open with focus on the Show grid toggle after layout"
    );
    let focused = t.ensure_node(ids::chart_settings_grid());
    assert_eq!(focused.role, ochart_ui::Role::CheckBox);

    let text = t.semantics_text();
    for needle in [
        "Candles",
        "Background",
        "Grid and crosshair",
        "Scales and price line",
        "Timezone and status line",
        "Watermark",
        "Reset defaults",
        "Done",
        "Changes apply immediately to every pane chart",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in dialog semantics"
        );
    }
    for field in ChartColorField::ALL {
        assert!(text.contains(field.label()), "missing label for {field:?}");
        let input = t
            .node(ids::chart_color_input(field.key()))
            .unwrap_or_else(|| panic!("missing hex input for {field:?}"));
        assert_eq!(input.role, ochart_ui::Role::TextInput);
        assert_eq!(input.name, field.label());
        let value = input.value.clone().unwrap_or_default();
        assert!(
            value.is_empty(),
            "default draft for {field:?} is empty: {value:?}"
        );
    }
    for toggle in [
        ids::chart_settings_grid(),
        ids::chart_settings_crosshair(),
        ids::chart_settings_price_scale(),
        ids::chart_settings_time_scale(),
        ids::chart_settings_price_line(),
        ids::chart_settings_countdown(),
        ids::chart_settings_status_ohlc(),
        ids::chart_settings_watermark_visible(),
    ] {
        let node = t.ensure_node(toggle);
        assert_eq!(node.role, ochart_ui::Role::CheckBox);
    }
    assert_eq!(
        t.ensure_node(ids::chart_settings_bg_mode()).role,
        ochart_ui::Role::ComboBox
    );
    assert_eq!(
        t.ensure_node(ids::chart_settings_timezone()).role,
        ochart_ui::Role::ComboBox
    );
    assert_eq!(
        t.ensure_node(ids::chart_settings_watermark_text()).role,
        ochart_ui::Role::TextInput
    );
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());

    // The whole dialog including the footer is reachable without scrolling at 1440x900.
    let done = t.ensure_node(ids::chart_settings_done());
    assert!(done.bounds.w > 0.0 && done.bounds.h > 0.0);
    let modal = t.ensure_node(ids::dlg_chart_settings());
    assert!(modal.bounds.x >= 0.0 && modal.bounds.right() <= 1440.0);
    assert!(modal.bounds.y >= 0.0 && modal.bounds.bottom() <= 900.0);
    t.click_id(ids::chart_settings_done());
    assert_eq!(t.app.dialog(), None);

    // Settings dialog has a Chart settings entry button.
    t.click_id(ids::top_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    t.click_id(ids::settings_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_grid()));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);

    // Command palette entry "chart settings".
    t.key_mods(Key::Char('k'), ctrl());
    assert!(t.output().palette_open);
    t.type_text("chart settings");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_grid()));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.run_command(CMD_CHART_SETTINGS));
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_grid()));
    // Close before the compact-layout checks below; the next open is tested from the command.
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.run_command(CMD_CHART_SETTINGS));
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();

    // At 1024x640 the modal fits horizontally inside the window and scrolls vertically.
    t.app.set_viewport(1024, 640, 1.0);
    t.frame();
    let modal = t.ensure_node(ids::dlg_chart_settings());
    assert!(modal.bounds.x >= 0.0, "modal x {}", modal.bounds.x);
    assert!(
        modal.bounds.right() <= 1024.5,
        "modal right {} wider than 1024",
        modal.bounds.right()
    );
    assert!(modal.bounds.y >= 0.0);
    assert!(modal.bounds.bottom() <= 640.5);
    // On the short window the body scrolls with the wheel; the footer Done button stays
    // reachable by scrolling to the bottom.
    let cx = modal.bounds.x + modal.bounds.w * 0.5;
    let cy = modal.bounds.y + modal.bounds.h * 0.5;
    t.wheel_event(cx, cy, -2000.0);
    t.frame();
    t.frame();
    let done = t.ensure_node(ids::chart_settings_done());
    assert!(
        done.bounds.w > 0.0 && done.bounds.h > 0.0,
        "Done reachable after scrolling at 1024x640: {:?}",
        done.bounds
    );
    assert!(done.bounds.y >= modal.bounds.y && done.bounds.bottom() <= modal.bounds.bottom() + 0.5);
    t.click_id(ids::chart_settings_done());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn chart_settings_apply_instantly_without_resetting_chart_state() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 400);
    assert!(t.app.run_command(&study_add_command("sma")));
    t.wait_until(Duration::from_secs(20), |app| {
        !app.app.pane_studies(0).is_empty()
            && app
                .app
                .pane_studies(0)
                .iter()
                .all(|study| study.status == StudyStatus::Ready)
    });

    // Draw a rectangle and zoom the view so we can prove edits keep view/drawings/studies.
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    t.click_id(ids::rail_tool(5));
    t.click_at(rect.x + rect.w * 0.30, rect.y + rect.h * 0.30);
    t.click_at(rect.x + rect.w * 0.55, rect.y + rect.h * 0.55);
    t.wheel_event(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5, 240.0);
    t.frame();
    let before_scale = t.app.pane_chart(0).unwrap().panes[0].time_scale;
    let before_drawings = t.app.pane_chart(0).unwrap().snapshot_drawings();
    let before_selection = t.app.pane_chart(0).unwrap().selection;
    let before_price_scale = t.app.pane_chart(0).unwrap().panes[0].price_scale.clone();
    let before_revision = {
        let tf = t.app.pane_chart(0).unwrap().transform(0).unwrap();
        (tf.index_to_x(0.0), tf.price_to_y(100.0))
    };
    assert_eq!(before_drawings.len(), 1);
    assert!(before_selection.is_some());
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("01:00"));

    t.click_id(ids::top_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();

    // Set every colour field through the dialog hex inputs.
    let mut colors = Vec::new();
    for (index, field) in ChartColorField::ALL.iter().copied().enumerate() {
        let color = Color::rgb(
            0x18 + (index as u8) * 13,
            0x30 + (index as u8) * 9,
            0x48 + (index as u8) * 5,
        );
        colors.push((field, color));
        let hex = format_hex_color(color);
        t.set_text_input(ids::chart_color_input(field.key()), &hex);
        assert_eq!(
            t.app.chart_settings().color(field),
            Some(color),
            "{field:?} applied from {hex}"
        );
        assert_eq!(t.app.chart_form_draft(field), hex);
        assert!(t.app.chart_form_error(field).is_none());
        let node = t.ensure_node(ids::chart_color_input(field.key()));
        assert_eq!(node.value.as_deref(), Some(hex.as_str()));
    }
    let color_of = |field: ChartColorField| colors.iter().find(|(f, _)| *f == field).unwrap().1;

    // Updates are visible on the chart immediately (no view/drawing/study reset).
    assert!(t.app.pane_chart(0).unwrap().theme.candle_body_up == color_of(ChartColorField::BodyUp));
    let pane_chart = t.app.pane_chart(0).unwrap();
    assert_eq!(
        pane_chart.panes[0].time_scale, before_scale,
        "zoom/pan preserved"
    );
    assert_eq!(pane_chart.snapshot_drawings(), before_drawings);
    assert_eq!(pane_chart.selection, before_selection);
    assert_eq!(pane_chart.panes[0].price_scale, before_price_scale);
    let tf = pane_chart.transform(0).unwrap();
    assert_eq!((tf.index_to_x(0.0), tf.price_to_y(100.0)), before_revision);
    assert_eq!(t.app.pane_studies(0).len(), 1);
    assert_eq!(t.app.pane_studies(0)[0].status, StudyStatus::Ready);

    // Individual display-list effects.
    assert!(chart_has_fill(
        t.app.pane_chart(0).unwrap(),
        color_of(ChartColorField::BodyUp)
    ));
    let solid_bg = color_of(ChartColorField::Background);
    assert_eq!(t.app.pane_chart(0).unwrap().theme.pane_background, solid_bg);
    assert_eq!(t.app.pane_chart(0).unwrap().theme.background, solid_bg);

    // Background mode dropdown -> Gradient: top/bottom overrides become gradient bands.
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    assert_eq!(
        t.app.chart_settings().background_mode,
        BackgroundMode::Gradient
    );
    let top = color_of(ChartColorField::GradientTop);
    let bottom = color_of(ChartColorField::GradientBottom);
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.pane_gradient,
        Some((top, bottom))
    );
    let plot = t.app.pane_chart(0).unwrap().layout().plots[0].main_plot;
    let items = t.app.pane_chart(0).unwrap().build_display_list().items;
    let band_fills: Vec<Color> = items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Rect {
                rect,
                radius,
                fill: Some(f),
                border: None,
            } if *radius == 0.0
                && (rect.x - plot.x).abs() < 0.01
                && (rect.w - plot.w).abs() < 0.01
                && rect.y >= plot.y - 0.01
                && rect.bottom() <= plot.bottom() + 0.01
                && rect.h < plot.h =>
            {
                Some(*f)
            }
            _ => None,
        })
        .collect();
    assert!(
        band_fills.len() >= 8,
        "gradient bands drawn ({})",
        band_fills.len()
    );
    assert_eq!(band_fills.first(), Some(&top));
    assert_eq!(band_fills.last(), Some(&bottom));
    let last_index = (band_fills.len() - 1) as f32;
    for (index, fill) in band_fills.iter().enumerate() {
        let expected = top.lerp(bottom, index as f32 / last_index);
        assert_eq!(*fill, expected, "band {index} color");
    }
    // Switching back to solid restores the solid override.
    t.choose_dropdown(ids::chart_settings_bg_mode(), 0);
    assert_eq!(
        t.app.chart_settings().background_mode,
        BackgroundMode::Solid
    );
    assert_eq!(t.app.pane_chart(0).unwrap().theme.pane_gradient, None);
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    assert!(t.app.pane_chart(0).unwrap().theme.pane_gradient.is_some());

    // Grid toggle + colour.
    let grid_color = color_of(ChartColorField::Grid);
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));
    t.click_id(ids::chart_settings_grid());
    assert!(!t.app.chart_settings().show_grid);
    t.frame();
    assert!(!chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));
    t.click_id(ids::chart_settings_grid());
    assert!(t.app.chart_settings().show_grid);
    t.frame();
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));

    // Crosshair colour + toggle.
    let crosshair_color = color_of(ChartColorField::Crosshair);
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.crosshair,
        crosshair_color
    );
    t.click_id(ids::chart_settings_crosshair());
    assert!(!t.app.chart_settings().show_crosshair);
    t.click_id(ids::chart_settings_crosshair());
    assert!(t.app.chart_settings().show_crosshair);
    t.frame();

    // Axis text colour renders tick labels in the override colour.
    let axis_color = color_of(ChartColorField::AxisText);
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.axis_text_color(),
        axis_color
    );
    let tinted = t
        .app
        .pane_chart(0)
        .unwrap()
        .build_display_list()
        .items
        .iter()
        .any(|item| matches!(item, DisplayItem::Text { color, .. } if *color == axis_color));
    assert!(tinted, "axis tick labels use the override colour");

    // Price line colour + toggle hides tag and countdown together.
    let price_color = color_of(ChartColorField::PriceLine);
    let tags = tag_rects(t.app.pane_chart(0).unwrap());
    assert!(tags.iter().any(|(_, fill)| *fill == Some(price_color)));
    assert!(t.app.pane_countdown_ms(0).is_some());
    t.click_id(ids::chart_settings_price_line());
    assert!(!t.app.chart_settings().show_price_line);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(tag_rects(t.app.pane_chart(0).unwrap()).is_empty());
    t.click_id(ids::chart_settings_price_line());
    t.frame();
    assert!(t.app.pane_countdown_ms(0).is_some());
    assert!(!tag_rects(t.app.pane_chart(0).unwrap()).is_empty());

    // Countdown toggle (default on).
    t.click_id(ids::chart_settings_countdown());
    assert!(!t.app.chart_settings().show_countdown);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    t.click_id(ids::chart_settings_countdown());
    t.frame();
    assert!(t.app.pane_countdown_ms(0).is_some());

    // Watermark toggle, text and colour.
    assert!(t.app.pane_chart(0).unwrap().watermark.is_none());
    t.click_id(ids::chart_settings_watermark_visible());
    assert!(t.app.chart_settings().show_watermark);
    t.frame();
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .watermark
            .as_ref()
            .map(|w| w.text.as_str()),
        Some("OCHART")
    );
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "OCHART"));
    t.set_text_input(ids::chart_settings_watermark_text(), "  My   Chart  ");
    assert_eq!(t.app.chart_settings().watermark_text, "My Chart");
    assert_eq!(t.app.chart_form_watermark_draft(), "  My   Chart  ");
    t.frame();
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "My Chart"));
    let mark_color = color_of(ChartColorField::Watermark);
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .watermark
            .as_ref()
            .map(|w| w.color),
        Some(mark_color)
    );

    // Status line OHLC toggle (checked after closing the modal: base-layer semantics are
    // replaced by the modal tree while a dialog is open).
    t.click_id(ids::chart_settings_status_ohlc());
    assert!(!t.app.chart_settings().show_status_ohlc);

    // Invalid colour input: visible validation error, draft kept, setting unchanged.
    let grid_before = t.app.chart_settings().grid_color;
    let crosshair_before = t.app.chart_settings().crosshair_color;
    for bad in ["#12", "not-a-colour", "#GGGGGG", "#1234567", ""] {
        if bad.is_empty() {
            continue;
        }
        t.set_text_input(ids::chart_color_input("grid"), bad);
        assert_eq!(
            t.app.chart_settings().grid_color,
            grid_before,
            "{bad} must not apply"
        );
        assert_eq!(t.app.chart_form_draft(ChartColorField::Grid), bad);
        assert!(t.app.chart_form_error(ChartColorField::Grid).is_some());
        let text = t.semantics_text();
        assert!(
            text.contains("Invalid colour"),
            "validation message for {bad}: {text}"
        );
        let node = t.ensure_node(ids::chart_color_input("grid"));
        assert_eq!(node.value.as_deref(), Some(bad));
    }
    // Another valid field still applies while Grid shows its error.
    t.set_text_input(ids::chart_color_input("crosshair"), "#123456");
    assert_eq!(
        t.app.chart_settings().crosshair_color,
        Some(Color::rgb(0x12, 0x34, 0x56))
    );
    assert_ne!(t.app.chart_settings().crosshair_color, crosshair_before);
    // Empty input clears the override back to the theme default (select all + Backspace).
    t.click_id(ids::chart_color_input("grid"));
    t.key_mods(Key::Char('a'), ctrl());
    t.key(Key::Backspace);
    t.frame();
    assert_eq!(t.app.chart_settings().grid_color, None);
    assert!(t.app.chart_form_error(ChartColorField::Grid).is_none());
    t.frame();
    assert!(!t.semantics_text().contains("Invalid colour"));
    // Valid input applies and clears the error.
    t.set_text_input(ids::chart_color_input("grid"), "#0A0B0C");
    assert_eq!(
        t.app.chart_settings().grid_color,
        Some(Color::rgb(0x0A, 0x0B, 0x0C))
    );
    assert!(!t.semantics_text().contains("Invalid colour"));

    // Closing keeps the chart state (drawings, studies, view) and all edits.
    t.click_id(ids::chart_settings_done());
    assert_eq!(t.app.dialog(), None);
    t.mouse_move(4.0, 4.0);
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.snapshot_drawings(), before_drawings);
    assert_eq!(chart.selection, before_selection);
    assert_eq!(chart.panes[0].time_scale, before_scale);
    assert_eq!(chart.panes[0].price_scale, before_price_scale);
    assert_eq!(t.app.pane_studies(0)[0].status, StudyStatus::Ready);
    assert!(t.app.chart_settings().show_watermark);
    let ohlc = pane_decimals_series(chart);
    let last = chart.panes[0].series.last_sample().unwrap();
    let expected = expected_ohlc(last.open, last.high, last.low, last.close, ohlc);
    assert!(
        !status_strip_text(&mut t).contains(&expected),
        "status OHLC hidden by toggle"
    );
    assert!(!status_strip_text(&mut t).contains(" H "));
    // Reopen the dialog and turn the status OHLC readout back on.
    t.click_id(ids::top_chart_settings());
    t.frame();
    t.click_id(ids::chart_settings_status_ohlc());
    assert!(t.app.chart_settings().show_status_ohlc);
    t.click_id(ids::chart_settings_done());
    t.mouse_move(4.0, 4.0);
    t.frame();
    let status = status_strip_text(&mut t);
    assert!(status.contains(&expected), "status OHLC restored: {status}");
}

#[test]
fn chart_settings_persist_reload_ignore_corrupt_lines_and_reset_defaults() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    t.click_id(ids::top_chart_settings());
    let set = |t: &mut TestApp, key: &str, value: &str| {
        t.set_text_input(ids::chart_color_input(key), value);
    };
    set(&mut t, "body_up", "#102030");
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    set(&mut t, "gradient_top", "#111111");
    set(&mut t, "gradient_bottom", "#222222");
    t.click_id(ids::chart_settings_grid());
    set(&mut t, "grid", "#333333");
    t.click_id(ids::chart_settings_crosshair());
    set(&mut t, "crosshair", "#444444");
    t.click_id(ids::chart_settings_price_scale());
    t.click_id(ids::chart_settings_time_scale());
    set(&mut t, "axis_text", "#555555");
    set(&mut t, "price_line", "#666666");
    t.click_id(ids::chart_settings_countdown());
    t.click_id(ids::chart_settings_status_ohlc());
    t.click_id(ids::chart_settings_watermark_visible());
    t.set_text_input(ids::chart_settings_watermark_text(), "OCHART PRO");
    set(&mut t, "watermark", "#777777");
    let zones = ochart_core::civil::TimeZone::available();
    let ny = zones
        .iter()
        .position(|zone| *zone == "America/New_York")
        .expect("New York zone");
    t.choose_dropdown(ids::chart_settings_timezone(), ny);
    assert_eq!(t.app.settings().timezone, "America/New_York");
    let expected = t.app.chart_settings().clone();
    assert_eq!(expected.background_mode, BackgroundMode::Gradient);
    assert!(!expected.show_grid && !expected.show_crosshair);
    assert!(!expected.show_price_scale && !expected.show_time_scale);
    assert!(!expected.show_countdown && !expected.show_status_ohlc);
    assert!(expected.show_watermark);
    t.click_id(ids::chart_settings_done());

    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    let prefs_path = root.workspace_dir().join("app-prefs.conf");
    let prefs_text = fs::read_to_string(&prefs_path).expect("prefs sidecar");
    for line in [
        "chart.body_up=#102030",
        "chart.background_mode=gradient",
        "chart.gradient_top=#111111",
        "chart.gradient_bottom=#222222",
        "chart.show_grid=0",
        "chart.grid=#333333",
        "chart.show_crosshair=0",
        "chart.crosshair=#444444",
        "chart.show_price_scale=0",
        "chart.show_time_scale=0",
        "chart.axis_text=#555555",
        "chart.price_line=#666666",
        "chart.show_price_line=1",
        "chart.show_countdown=0",
        "chart.show_status_ohlc=0",
        "chart.show_watermark=1",
        "chart.watermark_text=OCHART PRO",
        "chart.watermark=#777777",
    ] {
        assert!(
            prefs_text.contains(line),
            "missing {line:?} in sidecar:\n{prefs_text}"
        );
    }
    drop(t);

    // Reload: every chart setting and the timezone are restored and applied.
    let mut t2 = TestApp::launch(&root, 200);
    assert_eq!(*t2.app.chart_settings(), expected);
    assert_eq!(t2.app.settings().timezone, "America/New_York");
    t2.frame();
    let chart = t2.app.pane_chart(0).unwrap();
    assert_eq!(chart.theme.candle_body_up, Color::rgb(0x10, 0x20, 0x30));
    assert_eq!(
        chart.theme.pane_gradient,
        Some((Color::rgb(0x11, 0x11, 0x11), Color::rgb(0x22, 0x22, 0x22)))
    );
    assert!(!chart.theme.show_grid && !chart.theme.show_crosshair);
    assert!(!chart.theme.show_price_axis && !chart.theme.show_time_axis);
    assert_eq!(chart.theme.crosshair, Color::rgb(0x44, 0x44, 0x44));
    assert_eq!(chart.theme.axis_text_color(), Color::rgb(0x55, 0x55, 0x55));
    assert_eq!(
        chart.theme.price_line_color,
        Some(Color::rgb(0x66, 0x66, 0x66))
    );
    let mark = chart.watermark.as_ref().expect("watermark restored");
    assert_eq!(mark.text, "OCHART PRO");
    assert_eq!(mark.color, Color::rgb(0x77, 0x77, 0x77));
    assert_eq!(t2.app.pane_countdown_ms(0), None);
    let status_t2 = status_strip_text(&mut t2);
    assert!(
        !status_t2.contains(" H "),
        "status OHLC hidden after reload: {status_t2}"
    );
    drop(t2);

    // Corrupt / unknown sidecar lines are ignored without losing the valid ones.
    let corrupted = prefs_text
        .replace("chart.grid=#333333", "chart.grid=bogus")
        .replace("chart.show_crosshair=0", "chart.show_crosshair=perhaps")
        .replace(
            "chart.background_mode=gradient",
            "chart.background_mode=plasma",
        )
        + "chart.unknown_key=1\nchart.body_down=#12345\nchart.show_grid=notabool\n";
    fs::write(&prefs_path, corrupted).expect("write corrupt prefs");
    let t3 = TestApp::launch(&root, 200);
    let chart = t3.app.pane_chart(0).unwrap();
    assert_eq!(
        t3.app.chart_settings().candle_body_up,
        Some(Color::rgb(0x10, 0x20, 0x30))
    );
    assert_eq!(
        t3.app.chart_settings().grid_color,
        None,
        "bogus grid ignored"
    );
    assert!(
        t3.app.chart_settings().show_crosshair,
        "invalid bool ignored"
    );
    assert_eq!(
        t3.app.chart_settings().background_mode,
        BackgroundMode::Solid,
        "unknown mode ignored"
    );
    assert_eq!(t3.app.chart_settings().candle_body_down, None);
    assert_eq!(t3.app.chart_settings().watermark_text, "OCHART PRO");
    assert_eq!(t3.app.settings().timezone, "America/New_York");
    // Workspace preferences still mirror the valid show_grid=0.
    assert!(!t3.app.chart_settings().show_grid);
    assert_eq!(chart.theme.pane_gradient, None);
    drop(t3);

    // Without the sidecar, workspace preferences show_grid/show_crosshair still restore.
    fs::remove_file(&prefs_path).expect("remove sidecar");
    let t4 = TestApp::launch(&root, 200);
    assert!(!t4.app.chart_settings().show_grid);
    assert!(!t4.app.chart_settings().show_crosshair);
    assert_eq!(t4.app.chart_settings().candle_body_up, None);
    assert_eq!(
        t4.app.chart_settings().background_mode,
        BackgroundMode::Solid
    );
    // Timezone is a workspace preference, so it still restores without the sidecar.
    assert_eq!(t4.app.settings().timezone, "America/New_York");
    drop(t4);

    // Reset defaults restores appearance and UTC immediately and persists on save.
    let root2 = TestRoot::new();
    let mut r = TestApp::launch(&root2, 200);
    r.click_id(ids::top_chart_settings());
    r.set_text_input(ids::chart_color_input("body_up"), "#123456");
    r.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    r.set_text_input(ids::chart_color_input("gradient_top"), "#654321");
    r.click_id(ids::chart_settings_countdown());
    r.click_id(ids::chart_settings_status_ohlc());
    r.click_id(ids::chart_settings_watermark_visible());
    r.set_text_input(ids::chart_settings_watermark_text(), "CUSTOM");
    r.choose_dropdown(ids::chart_settings_timezone(), ny);
    r.frame();
    assert!(!r.app.chart_settings().show_countdown);
    assert!(r.app.pane_chart(0).unwrap().watermark.is_some());
    assert!(!r.semantics_text().contains("Invalid colour"));
    r.click_id(ids::chart_settings_reset());
    assert_eq!(
        r.app.dialog(),
        Some(Dialog::ChartSettings),
        "dialog stays open"
    );
    assert_eq!(*r.app.chart_settings(), ChartSettings::default());
    assert_eq!(r.app.settings().timezone, "UTC");
    r.frame();
    let chart = r.app.pane_chart(0).unwrap();
    assert_eq!(chart.theme.candle_body_up, Color::TRANSPARENT);
    assert_eq!(chart.theme.pane_gradient, None);
    assert!(chart.theme.show_grid && chart.theme.show_crosshair);
    assert!(chart.theme.show_price_axis && chart.theme.show_time_axis);
    assert!(chart.watermark.is_none());
    assert!(r.app.pane_countdown_ms(0).is_some());
    for field in ChartColorField::ALL {
        assert_eq!(r.app.chart_form_draft(field), "", "{field:?} draft cleared");
        let input = r.ensure_node(ids::chart_color_input(field.key()));
        assert!(input.value.clone().unwrap_or_default().is_empty());
    }
    assert_eq!(
        r.ensure_node(ids::chart_settings_watermark_text())
            .value
            .as_deref(),
        Some("OCHART")
    );
    r.click_id(ids::chart_settings_done());
    r.mouse_move(4.0, 4.0);
    r.frame();
    let status_r = status_strip_text(&mut r);
    assert!(
        status_r.contains(" H "),
        "status OHLC restored after reset: {status_r}"
    );
    r.app.save_snapshot().expect("snapshot after reset");
    r.wait_saved();
    let reset_prefs = fs::read_to_string(root2.workspace_dir().join("app-prefs.conf")).unwrap();
    for line in [
        "chart.background_mode=solid",
        "chart.show_grid=1",
        "chart.show_crosshair=1",
        "chart.show_countdown=1",
        "chart.show_status_ohlc=1",
        "chart.show_watermark=0",
        "chart.watermark_text=OCHART",
        "chart.body_up=\n",
        "chart.gradient_top=\n",
    ] {
        assert!(
            reset_prefs.contains(line),
            "reset sidecar missing {line:?}:\n{reset_prefs}"
        );
    }
    drop(r);
    let r2 = TestApp::launch(&root2, 200);
    assert_eq!(*r2.app.chart_settings(), ChartSettings::default());
    assert_eq!(r2.app.settings().timezone, "UTC");
}

// ----- tests: countdown, source clock, status line, layout ------------------------------

#[test]
fn countdown_demo_all_timeframes_and_toggles() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    // The deterministic demo clock starts at the data end time (Thu 2026-01-01 00:00:00 UTC),
    // an exact bucket boundary, so every timeframe shows its full duration at launch.
    assert_eq!(t.app.demo_clock_now_ms(), DEMO_END_TIME_MS);
    let expected = [
        (Timeframe::M1, "01:00"),
        (Timeframe::M5, "05:00"),
        (Timeframe::M15, "15:00"),
        (Timeframe::M30, "30:00"),
        (Timeframe::H1, "01:00:00"),
        (Timeframe::H4, "04:00:00"),
        (Timeframe::D1, "1d 00:00"),
        (Timeframe::W1, "7d 00:00"),
    ];
    for (tf, _label) in expected {
        assert_eq!(
            countdown_remaining_ms(tf, DEMO_END_TIME_MS, None),
            Some(tf.duration_ms()),
            "{tf}: remaining at bucket start"
        );
    }
    for (index, (tf, label)) in expected.into_iter().enumerate() {
        assert_eq!(Timeframe::ALL[index], tf);
        t.choose_dropdown(ids::top_timeframe(), index);
        t.wait_until(Duration::from_secs(15), |app| {
            app.app.pane_timeframe(0) == Some(tf)
                && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
                && app.app.pending_jobs() == 0
        });
        t.frame();
        assert_eq!(
            t.app.pane_countdown_text(0).as_deref(),
            Some(label),
            "{tf} countdown"
        );
        let chart = t.app.pane_chart(0).unwrap();
        assert!(
            chart_has_text(chart, label),
            "{tf}: countdown label {label} rendered in the chart display list"
        );
        let layout = chart.layout();
        let axis = layout.plots[0].price_axis;
        let items = chart.build_display_list().items;
        let placed = items.iter().any(|item| match item {
            DisplayItem::Text {
                x,
                max_width: Some(width),
                text,
                ..
            } if text == label => *x >= axis.x && *x + *width <= axis.right() + 0.01,
            _ => false,
        });
        assert!(placed, "{tf}: countdown sits inside the price axis column");
    }

    // Toggles: countdown off hides it; price line off hides the tag and the countdown follows.
    t.click_id(ids::top_chart_settings());
    t.click_id(ids::chart_settings_countdown());
    assert!(!t.app.chart_settings().show_countdown);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    t.click_id(ids::chart_settings_countdown());
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("7d 00:00"));
    t.click_id(ids::chart_settings_price_line());
    assert!(!t.app.chart_settings().show_price_line);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(tag_rects(t.app.pane_chart(0).unwrap()).is_empty());
    assert!(!chart_has_text(t.app.pane_chart(0).unwrap(), "7d 00:00"));
    t.click_id(ids::chart_settings_price_line());
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("7d 00:00"));
    t.click_id(ids::chart_settings_done());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn countdown_demo_clock_rolls_over_and_hides_in_replay_and_dataset() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("01:00"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "01:00"));
    t.advance_ms(1_000);
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:59"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:59"));
    t.advance_ms(58_000);
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:01"));
    t.advance_ms(500);
    t.frame();
    assert_eq!(
        t.app.pane_countdown_text(0).as_deref(),
        Some("00:01"),
        "positive remainder rounds up to one second"
    );
    // Exactly at the bucket boundary the countdown rolls to the next candle (01:00), never 00:00.
    t.advance_ms(500);
    t.frame();
    assert_eq!(t.app.demo_clock_now_ms(), DEMO_END_TIME_MS + 60_000);
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("01:00"));
    assert!(!chart_has_text(t.app.pane_chart(0).unwrap(), "00:00"));
    t.advance_ms(1_000);
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:59"));

    // Dialog toggles.
    t.click_id(ids::top_chart_settings());
    t.click_id(ids::chart_settings_countdown());
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(!chart_has_text(t.app.pane_chart(0).unwrap(), "00:59"));
    t.click_id(ids::chart_settings_countdown());
    t.click_id(ids::chart_settings_price_line());
    t.frame();
    assert_eq!(
        t.app.pane_countdown_ms(0),
        None,
        "follows last-price label visibility"
    );
    assert!(tag_rects(t.app.pane_chart(0).unwrap()).is_empty());
    t.click_id(ids::chart_settings_price_line());
    t.click_id(ids::chart_settings_done());
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:59"));

    // Replay hides the countdown on the replayed pane and restores it on exit.
    t.click_id(ids::top_replay());
    assert_eq!(t.app.dialog(), Some(Dialog::ReplayStart));
    t.click_id(ids::replay_start_begin());
    t.frame();
    t.frame();
    assert!(t.app.replay_cursor().total > 0);
    assert_eq!(t.app.pane_countdown_ms(0), None, "hidden while replaying");
    assert!(!chart_has_text(t.app.pane_chart(0).unwrap(), "00:59"));
    t.click_id(ids::replay_exit());
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.pane_countdown_ms(0).is_some()
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pending_jobs() == 0
    });
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:59"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:59"));

    // Dataset panes are frozen historical data: no countdown and no source clock.
    let csv = root.path().join("countdown_ds.csv");
    fs::write(
        &csv,
        "time,open,high,low,close,volume\n1767225480000,100,102,99,101,10\n1767225540000,101,103,100,102,12\n1767225600000,102,104,101,103,14\n",
    )
    .expect("write dataset csv");
    assert!(t.app.run_command(ochart::commands::CMD_IMPORT));
    t.frame();
    t.set_text_input(ids::import_path(), &csv.display().to_string());
    t.set_text_input(ids::import_dataset(), "countdown_ds");
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(10), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });
    t.click_id(ids::import_open());
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.pane_dataset(0) == Some("countdown_ds")
            && app.app.pending_jobs() == 0
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
    });
    t.frame();
    assert_eq!(t.app.pane_source_now_ms(0), None);
    assert_eq!(t.app.countdown_for_pane(0), None);
    assert_eq!(t.app.pane_countdown_ms(0), None);
}

#[test]
fn source_clock_mock_offset_drives_live_countdown_and_status_stays_live_through_stale() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let rows = history_rows(base, 4);
    let klines = binance_kline_history(&rows);
    let server = binance_dynamic_server(klines, 3_500);
    let forming_time = floor_minute(START_TIME_MS);
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            104.0,
            106.0,
            103.0,
            105.0,
            5.0,
            false,
        )),
        WsStep::Sleep(2_000),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            104.0,
            108.0,
            103.0,
            107.0,
            7.0,
            false,
        )),
        WsStep::Sleep(20_000),
    ]]);
    let probe = Arc::new(BlockingProbe::new());
    let provider = BinanceMockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t = launch_live_with_probe(&root, provider, live_options(60_000), Arc::clone(&probe));
    t.choose_dropdown(ids::top_venue(), 1);
    wait_for(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.source_clock_synced("BINANCE")
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(105.0)
    });
    t.frame();
    let offset = t.app.source_clock_offset_ms("BINANCE");
    assert!(
        (3_300..4_000).contains(&offset),
        "server clock offset {offset} ms"
    );
    assert!(
        probe.source_clock_calls() >= 1,
        "clock sampled on a worker thread"
    );
    assert_eq!(
        probe.violations(),
        0,
        "clock work never ran on the UI thread"
    );

    // Local clock would show 00:55 at 14:32:05; the +3.5 s venue offset shows 00:52.
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:52"));
    let chart = t.app.pane_chart(0).unwrap();
    assert!(chart_has_text(chart, "00:52"));
    assert!(!chart_has_text(chart, "00:55"));
    let decimals = pane_decimals_series(t.app.pane_chart(0).unwrap());
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_ohlc(104.0, 106.0, 103.0, 105.0, decimals)),
        "status line shows the forming bar tick: {status}"
    );

    // A second forming update replaces the first and updates the status OHLC readout.
    wait_for(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(107.0)
    });
    t.frame();
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_ohlc(104.0, 108.0, 103.0, 107.0, decimals)),
        "status line follows the latest forming tick: {status}"
    );
    assert_eq!(
        t.app.pane_bar_count(0),
        4,
        "forming ticks never enter closed history"
    );
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:52"));

    // Advancing the app clock 55 s: still Live; source clock now 14:33:03.5 -> next candle
    // closes at 14:34:00 -> 00:57 (local clock would read 01:00).
    t.advance_ms(55_000);
    t.frame();
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Live));
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:57"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:57"));

    // Advancing another 70 s without data marks the feed STALE (threshold 60 s); the source
    // clock keeps the countdown visible: 14:34:13.5 -> closes 14:35:00 -> 00:47.
    t.advance_ms(70_000);
    t.frame();
    t.frame();
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Stale));
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:47"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:47"));

    // Back to the demo venue: deterministic demo clock has elapsed 125 s -> 00:55.
    t.choose_dropdown(ids::top_venue(), 0);
    wait_for(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Demo)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) > 0
    });
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:55"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:55"));
    assert_eq!(probe.violations(), 0);
    let _ = server.paths();
}

#[test]
fn source_clock_failure_falls_back_to_local_clock_and_retries() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let rows = history_rows(base, 4);
    let klines = binance_kline_history(&rows);
    let clock_ok = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&clock_ok);
    let server = DynamicHttpServer::start(move |path| {
        if path.starts_with("/api/v3/time") {
            if flag.load(Ordering::SeqCst) {
                let server_ms = ochart::source_clock::local_unix_ms() + 3_500;
                (200, Vec::new(), format!("{{\"serverTime\":{server_ms}}}"))
            } else {
                (500, Vec::new(), String::from("{}"))
            }
        } else if path.starts_with("/api/v3/exchangeInfo") {
            (
                200,
                Vec::new(),
                String::from(
                    "{\"symbols\":[{\"symbol\":\"BTCUSDT\",\"status\":\"TRADING\",\"baseAsset\":\"BTC\",\"quoteAsset\":\"USDT\",\"isSpotTradingAllowed\":true}]}",
                ),
            )
        } else if path.contains("klines") {
            (200, Vec::new(), klines.clone())
        } else {
            (404, Vec::new(), String::from("{}"))
        }
    });
    let forming_time = floor_minute(START_TIME_MS);
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            104.0,
            106.0,
            103.0,
            105.0,
            5.0,
            false,
        )),
        WsStep::Sleep(20_000),
    ]]);
    let probe = Arc::new(BlockingProbe::new());
    let provider = BinanceMockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t =
        launch_live_with_probe(&root, provider, live_options(1_000_000), Arc::clone(&probe));
    t.choose_dropdown(ids::top_venue(), 1);
    wait_for(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.source_clock_error("BINANCE").is_some()
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(105.0)
    });
    t.frame();
    assert!(!t.app.source_clock_synced("BINANCE"));
    assert_eq!(t.app.source_clock_offset_ms("BINANCE"), 0);
    assert!(probe.source_clock_calls() >= 1);
    assert_eq!(probe.violations(), 0);
    // Local clock fallback: 14:32:05 -> 00:55.
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:55"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:55"));
    let time_requests = |server: &DynamicHttpServer| {
        server
            .paths()
            .iter()
            .filter(|path| path.starts_with("/api/v3/time"))
            .count()
    };
    assert_eq!(time_requests(&server), 1, "one failed sample so far");

    // The venue clock recovers; the retry fires 15 s of app time after the failure.
    clock_ok.store(true, Ordering::SeqCst);
    t.advance_ms(15_000);
    t.frame();
    wait_for(&mut t, Duration::from_secs(10), |app| {
        app.app.source_clock_synced("BINANCE") && app.app.source_clock_error("BINANCE").is_none()
    });
    t.frame();
    assert!(
        time_requests(&server) >= 2,
        "retry sampled the venue clock again"
    );
    let offset = t.app.source_clock_offset_ms("BINANCE");
    assert!((3_300..4_000).contains(&offset), "retried offset {offset}");
    // Source clock = 14:32:20 + 3.5 s = 14:32:23.5 -> closes 14:33:00 -> 00:37.
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:37"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:37"));
    assert_eq!(probe.violations(), 0);
}

#[test]
fn countdown_hidden_while_live_feed_is_offline_and_returns_after_retry() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let rows = history_rows(base, 4);
    let klines = binance_kline_history(&rows);
    let server = binance_dynamic_server(klines, 3_500);
    let forming_time = floor_minute(START_TIME_MS);
    let ws = MockWsServer::start_with_fallback(
        vec![
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT",
                "1m",
                forming_time,
                104.0,
                106.0,
                103.0,
                105.0,
                5.0,
                false,
            )),
            WsStep::Sleep(20_000),
        ],
    );
    let provider = BinanceMockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options(1_000_000);
    options.max_attempts = 2;
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let mut t = launch_live(&root, provider, options);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_for(&mut t, Duration::from_secs(15), |app| {
        matches!(app.app.pane_feed_state(0), Some(PaneFeedState::Offline(_)))
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 4
    });
    t.frame();
    assert_eq!(
        t.app.countdown_for_pane(0),
        None,
        "offline hides the countdown"
    );
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(
        t.app.pane_source_now_ms(0).is_some(),
        "clock estimate still exists"
    );
    let chart = t.app.pane_chart(0).unwrap();
    assert!(
        !tag_rects(chart).is_empty(),
        "cached bars and last-price tag remain"
    );
    assert!(
        !chart_texts(chart)
            .iter()
            .any(|text| text.contains("00:52") || text.contains("00:55"))
    );

    // Retry heals the feed; the countdown returns using the venue clock offset.
    t.click_id(ids::pane_feed_retry(0));
    wait_for(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(105.0)
            && app.app.source_clock_synced("BINANCE")
    });
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("00:52"));
    assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "00:52"));
}

#[test]
fn status_line_shows_ohlc_change_hover_toggle_and_replay_cursor() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    t.mouse_move(4.0, 4.0);
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    let decimals = pane_decimals_series(chart);
    let last = chart.panes[0].series.last_sample().expect("last bar");
    let expected_last = expected_ohlc(last.open, last.high, last.low, last.close, decimals);
    let status = status_strip_text(&mut t);
    assert!(status.contains(&expected_last), "status OHLC: {status}");
    assert!(
        status.contains("+") || status.contains("-"),
        "signed change text conveys direction without colour: {status}"
    );
    assert!(
        status.contains("(") && status.contains("%)"),
        "percent shown: {status}"
    );

    // Hover an earlier visible bar: the status line follows the crosshair bar.
    let (x, y, mid, hovered) = {
        let chart = t.app.pane_chart(0).unwrap();
        let plot = chart.layout().plots[0].main_plot;
        let total = chart.panes[0].series.total_slots();
        let (first, last_visible) = chart.panes[0]
            .time_scale
            .data_range(plot.w, total)
            .expect("range");
        let mid = (first + last_visible) / 2;
        let bar = chart.panes[0].series.sample_at(mid).expect("hovered bar");
        let tf = chart.transform(0).expect("transform");
        (
            tf.index_to_x(mid as f32),
            tf.price_to_y(bar.close),
            mid,
            (bar.open, bar.high, bar.low, bar.close),
        )
    };
    let expected_hover = expected_ohlc(hovered.0, hovered.1, hovered.2, hovered.3, decimals);
    assert_ne!(expected_hover, expected_last);
    t.mouse_move(x, y);
    t.frame();
    t.frame();
    assert_eq!(
        t.app
            .pane_chart(0)
            .unwrap()
            .crosshair_info()
            .and_then(|info| info.bar_index),
        Some(mid)
    );
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_hover),
        "hovered bar OHLC in status: {status}"
    );
    assert!(!status.contains(&expected_last));

    // Leaving the chart returns the status line to the latest bar.
    t.mouse_move(4.0, 4.0);
    t.frame();
    t.frame();
    assert!(status_strip_text(&mut t).contains(&expected_last));

    // Toggle off / on through the chart settings dialog.
    t.click_id(ids::top_chart_settings());
    t.click_id(ids::chart_settings_status_ohlc());
    t.click_id(ids::chart_settings_done());
    t.mouse_move(4.0, 4.0);
    t.frame();
    let status = status_strip_text(&mut t);
    assert!(
        !status.contains(" H ") && !status.contains(&expected_last),
        "{status}"
    );
    t.click_id(ids::top_chart_settings());
    t.click_id(ids::chart_settings_status_ohlc());
    t.click_id(ids::chart_settings_done());
    t.mouse_move(4.0, 4.0);
    t.frame();
    assert!(status_strip_text(&mut t).contains(&expected_last));

    // Replay: the status line reads the cursor bar and steps with replay.
    t.click_id(ids::top_replay());
    t.click_id(ids::replay_start_begin());
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.replay_cursor().total == 300
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
    });
    t.frame();
    let revealed = t.app.replay_cursor().revealed;
    assert_eq!(revealed, 1, "replay starts on the first bar");
    let bar = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .sample_at(0)
        .expect("cursor bar");
    let expected_cursor = expected_ohlc(bar.open, bar.high, bar.low, bar.close, decimals);
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_cursor),
        "cursor bar OHLC: {status}"
    );
    assert!(!status.contains(&expected_last));

    t.click_id(ids::replay_step());
    t.frame();
    let revealed2 = t.app.replay_cursor().revealed;
    assert_eq!(revealed2, 2);
    let bar2 = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .sample_at(1)
        .expect("second bar");
    let expected_cursor2 = expected_ohlc(bar2.open, bar2.high, bar2.low, bar2.close, decimals);
    assert_ne!(expected_cursor, expected_cursor2);
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_cursor2),
        "status updated after replay step: {status}"
    );
    assert!(!status.contains(&expected_cursor));
    t.click_id(ids::replay_exit());
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.pane_countdown_ms(0).is_some() && app.app.pending_jobs() == 0
    });
}

#[test]
fn layout_left_rail_center_chart_right_watchlist_scales_and_toolbar_fit() {
    for (width, height, dpi) in [
        (1440u32, 900u32, 1.0f32),
        (1024, 640, 1.0),
        (1280, 800, 1.25),
    ] {
        let root = TestRoot::new();
        let mut t = TestApp::launch(&root, 200);
        t.app.set_viewport(width, height, dpi);
        t.frame();
        t.frame();
        let label = format!("{width}x{height}@{dpi}");
        assert_eq!(t.output().size, (width, height), "{label}");
        let phys_w = width as f32;
        let phys_h = height as f32;

        // Chart column sits between the left rail and the right watchlist.
        let chart_rect = t.app.pane_chart_rect(0).expect("chart rect");
        assert!(chart_rect.x > 0.0 && chart_rect.right() < phys_w, "{label}");
        assert!(chart_rect.bottom() < phys_h, "{label}");
        let rail_tool = t.ensure_node(ids::rail_tool(0));
        assert!(
            rail_tool.bounds.x >= -0.5 && rail_tool.bounds.right() <= chart_rect.x + 0.5,
            "{label}: rail {:?} left of chart {:?}",
            rail_tool.bounds,
            chart_rect
        );
        let rail_magnet = t.ensure_node(ids::rail_magnet());
        assert!(rail_magnet.bounds.right() <= chart_rect.x + 0.5, "{label}");
        let watch = t.ensure_node(ids::wl_frame());
        assert!(
            watch.bounds.x >= chart_rect.right() - 0.5,
            "{label}: watchlist {:?} right of chart {:?}",
            watch.bounds,
            chart_rect
        );
        assert!(watch.bounds.right() <= phys_w + 0.5, "{label}");
        assert!(watch.bounds.x > phys_w * 0.55, "{label}");
        let wl_list = t.ensure_node(ids::wl_list());
        assert!(wl_list.bounds.x >= watch.bounds.x - 0.5);
        assert!(wl_list.bounds.right() <= watch.bounds.right() + 0.5);

        // Engine scales: right price axis and bottom time axis inside the chart column.
        let chart = t.app.pane_chart(0).unwrap();
        let layout = chart.layout();
        let plot = layout.plots[0].main_plot;
        let axis = layout.plots[0].price_axis;
        let time_axis = layout.time_axis;
        assert!((plot.x - chart_rect.x).abs() < 1.0, "{label}");
        assert!((plot.y - chart_rect.y).abs() < 1.0, "{label}");
        assert!((axis.x - plot.right()).abs() < 1.0, "{label}");
        assert!((axis.right() - chart_rect.right()).abs() < 1.0, "{label}");
        assert!(axis.w > 20.0, "{label}: price axis width {}", axis.w);
        assert!((time_axis.y - plot.bottom()).abs() < 1.0, "{label}");
        assert!(
            (time_axis.bottom() - chart_rect.bottom()).abs() < 1.0,
            "{label}"
        );
        assert!(
            time_axis.h > 10.0,
            "{label}: time axis height {}",
            time_axis.h
        );
        assert!(
            plot.w > 250.0 && plot.h > 200.0,
            "{label}: plot {}x{}",
            plot.w,
            plot.h
        );

        // Top toolbar spans the window; every leaf control fits without overlap.
        let topbar = t.ensure_node(TestApp::id("topbar"));
        assert!((topbar.bounds.x - 0.0).abs() < 1.0, "{label}");
        assert!((topbar.bounds.y - 0.0).abs() < 1.0, "{label}");
        assert!(
            (topbar.bounds.w - phys_w).abs() < 1.0,
            "{label}: toolbar {:?}",
            topbar.bounds
        );
        let mut top_leaves = Vec::new();
        collect_leaves(&topbar, &mut top_leaves);
        let mut spans: Vec<(f32, f32, String)> = Vec::new();
        for leaf in &top_leaves {
            assert!(
                leaf.bounds.x >= topbar.bounds.x - 0.5
                    && leaf.bounds.right() <= topbar.bounds.right() + 0.5,
                "{label}: toolbar leaf {:?} out of bounds {:?}",
                leaf.name,
                leaf.bounds
            );
            assert!(
                leaf.bounds.w > 0.0,
                "{label}: zero-width toolbar leaf {:?}",
                leaf.name
            );
            spans.push((leaf.bounds.x, leaf.bounds.right(), leaf.name.clone()));
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in spans.windows(2) {
            assert!(
                pair[1].0 >= pair[0].1 - 0.5,
                "{label}: toolbar overlap {:?} / {:?}",
                pair[0],
                pair[1]
            );
        }
        for (name, control) in [
            ("search", ids::top_search()),
            ("venue", ids::top_venue()),
            ("symbol", ids::top_symbol()),
            ("timeframe", ids::top_timeframe()),
            ("indicator", ids::top_indicator()),
            ("layout", ids::top_layout()),
            ("replay", ids::top_replay()),
            ("alerts", ids::top_alerts()),
            ("notifications", ids::top_notifications()),
            ("studies", ids::top_studies()),
            ("export", ids::top_export()),
            ("chart settings", ids::top_chart_settings()),
            ("palette", ids::top_palette()),
            ("settings", ids::top_settings()),
        ] {
            let node = t.ensure_node(control);
            assert!(
                node.bounds.w > 0.0 && node.bounds.right() <= phys_w + 0.5,
                "{label}: {name} {:?} outside toolbar",
                node.bounds
            );
        }
        let chart_button = t.ensure_node(ids::top_chart_settings());
        assert_eq!(chart_button.name, "Chart settings");

        // Status strip: leaves fit and never overlap horizontally.
        let status = t.ensure_node(ids::status_bar());
        let mut status_leaves = Vec::new();
        collect_leaves(&status, &mut status_leaves);
        let mut status_spans: Vec<(f32, f32, String)> = Vec::new();
        for leaf in &status_leaves {
            assert!(
                leaf.bounds.x >= status.bounds.x - 0.5
                    && leaf.bounds.right() <= status.bounds.right() + 0.5
                    && leaf.bounds.y >= status.bounds.y - 0.5
                    && leaf.bounds.bottom() <= status.bounds.bottom() + 0.5,
                "{label}: status leaf {:?} {:?} outside {:?}",
                leaf.name,
                leaf.bounds,
                status.bounds
            );
            status_spans.push((leaf.bounds.x, leaf.bounds.right(), leaf.name.clone()));
        }
        assert!(
            status_spans.len() >= 5,
            "{label}: status leaves {}",
            status_spans.len()
        );
        status_spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in status_spans.windows(2) {
            assert!(
                pair[1].0 >= pair[0].1 - 0.5,
                "{label}: status strip overlap {:?} / {:?}",
                pair[0],
                pair[1]
            );
        }
        let status_text = status_strip_text(&mut t);
        assert!(
            status_text.contains(" H "),
            "{label}: OHLC in status strip: {status_text}"
        );

        // Controls stay reachable at this size.
        t.click_id(ids::top_chart_settings());
        assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
        let modal = t.ensure_node(ids::dlg_chart_settings());
        assert!(
            modal.bounds.x >= 0.0 && modal.bounds.right() <= phys_w + 0.5,
            "{label}"
        );
        t.click_id(ids::chart_settings_done());
        t.frame();
        t.click_id(ids::rail_tool(5));
        assert_eq!(
            t.app.pane_chart(0).unwrap().drawing_tool.label(),
            "Rectangle"
        );
        t.click_id(ids::rail_tool(0));
        let before_syms = t.app.watchlist().len();
        t.click_id(ids::wl_add());
        t.frame();
        assert_eq!(t.app.watchlist().len(), before_syms + 1);
        t.click_id(ids::wl_remove());
        t.frame();
        assert_eq!(t.app.watchlist().len(), before_syms);

        // Ctrl+B hides the right watchlist and the chart expands to fill the freed width.
        let chart_w_with_watch = t.app.pane_chart_rect(0).unwrap().w;
        t.key_mods(Key::Char('b'), ctrl());
        t.frame();
        t.frame();
        assert!(!t.app.watchlist_visible());
        assert!(t.node(ids::wl_frame()).is_none());
        let expanded = t.app.pane_chart_rect(0).unwrap();
        assert!(
            expanded.w > chart_w_with_watch + 50.0,
            "{label}: chart width {} -> {}",
            chart_w_with_watch,
            expanded.w
        );
        let rail_after = t.ensure_node(ids::rail_tool(0));
        assert!(rail_after.bounds.right() <= expanded.x + 0.5);
        assert!((expanded.right() - phys_w).abs() < 1.0);
        t.key_mods(Key::Char('b'), ctrl());
        t.frame();
        t.frame();
        assert!(t.app.watchlist_visible());
        t.ensure_node(ids::wl_frame());
    }
}

// ----- tests: micro-priced instruments and Chart settings focus/Esc regressions (issue #64) ---

#[test]
fn micro_priced_pane_shows_nonzero_header_status_and_axis_ticks() {
    // Values shaped like BINANCE PEPEUSDT (~0.0000037-0.0000039) in the mock live feed.
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let rows = vec![
        (
            base, 0.00000370, 0.00000375, 0.00000368, 0.00000373, 1_000.0,
        ),
        (
            base + MINUTE,
            0.00000373,
            0.00000380,
            0.00000371,
            0.00000378,
            1_001.0,
        ),
        (
            base + 2 * MINUTE,
            0.00000378,
            0.00000385,
            0.00000376,
            0.00000382,
            1_002.0,
        ),
        (
            base + 3 * MINUTE,
            0.00000382,
            0.00000388,
            0.00000380,
            0.00000386,
            1_003.0,
        ),
    ];
    let klines = binance_kline_history(&rows);
    let server = binance_dynamic_server(klines, 0);
    let forming_time = floor_minute(START_TIME_MS);
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            0.00000386,
            0.00000394,
            0.00000385,
            0.00000391,
            1_500.0,
            false,
        )),
        WsStep::Sleep(20_000),
    ]]);
    let provider = BinanceMockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t = launch_live(&root, provider, live_options(60_000));
    t.choose_dropdown(ids::top_venue(), 1);
    wait_for(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app
                .app
                .pane_forming(0)
                .is_some_and(|bar| (bar.close() - 0.00000391).abs() < 1e-12)
    });
    // The 4-bar mock history sits at the left edge, so the app may kick off one
    // automatic older-history page fetch; wait for that to finish (or stay idle) so the
    // header shows the OHLC readout instead of the transient "Loading older..." caption.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let header = loop {
        t.frame();
        let text = node_text(&mut t, ids::pane_header(0));
        if text.contains("O ") && !text.contains("Loading older") {
            break text;
        }
        assert!(
            std::time::Instant::now() <= deadline,
            "pane header never settled to OHLC readout: {text}"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    t.frame();

    let open = 0.00000386;
    let high = 0.00000394;
    let low = 0.00000385;
    let close = 0.00000391;
    let decimals = pane_decimals_series(t.app.pane_chart(0).unwrap());
    assert_eq!(decimals, 8, "micro-priced pane should keep 8 decimals");

    // Pane header OHLC readout: non-zero, correctly rounded, no clamped 0.0000.
    let expected_header = format!(
        "O {} H {} L {} C {}",
        format_price(open, decimals),
        format_price(high, decimals),
        format_price(low, decimals),
        format_price(close, decimals)
    );
    assert!(
        header.contains(&expected_header),
        "pane header OHLC: {header} (expected {expected_header})"
    );
    assert!(
        !header.contains("O 0.0000 "),
        "header collapsed to zeros: {header}"
    );

    // Bottom status strip OHLC + signed change uses the same decimals as the tag.
    let status = status_strip_text(&mut t);
    let expected_status = expected_ohlc(open, high, low, close, decimals);
    assert!(
        status.contains(&expected_status),
        "status OHLC: {status} (expected {expected_status})"
    );
    assert!(
        !status.contains("O 0.0000 "),
        "status collapsed to zeros: {status}"
    );

    // Engine price-axis tick labels are non-zero, exact and fit inside the price axis.
    let chart = t.app.pane_chart(0).unwrap();
    let tf = chart.transform(0).expect("transform");
    let layout = chart.layout();
    let axis = layout.plots[0].price_axis;
    let expected_ticks = price_ticks(&tf.price, tf.plot.y, tf.plot.h, 10);
    let expected_labels: Vec<String> = expected_ticks
        .iter()
        .map(|tick| tick.label.clone())
        .collect();
    assert!(
        expected_labels.len() >= 2,
        "expected micro tick labels: {expected_labels:?}"
    );
    assert!(
        expected_labels
            .iter()
            .all(|label| label.parse::<f64>().is_ok_and(|value| value > 0.0)),
        "engine tick labels must not be zero: {expected_labels:?}"
    );
    let mut axis_texts: Vec<(String, Option<f32>)> = Vec::new();
    for item in chart.build_display_list().items {
        if let DisplayItem::Text {
            x, max_width, text, ..
        } = item
            && x >= axis.x - 0.5
            && x <= axis.right() + 0.5
        {
            axis_texts.push((text, max_width));
        }
    }
    let shown_ticks = axis_texts
        .iter()
        .filter(|(text, _)| expected_labels.contains(text))
        .count();
    assert!(
        shown_ticks >= 2,
        "axis should show non-zero engine tick labels {expected_labels:?}; got {axis_texts:?}"
    );
    let tag = format_price(close, decimals);
    assert!(
        axis_texts.iter().any(|(text, _)| *text == tag),
        "last-price tag {tag:?} missing from axis texts: {axis_texts:?}"
    );
    for (text, max_width) in &axis_texts {
        if text.contains(':') {
            continue; // countdown label
        }
        let value: f64 = text
            .replace(',', "")
            .parse()
            .unwrap_or_else(|_| panic!("non-numeric price-axis text {text:?}"));
        assert!(value > 0.0, "price-axis label collapsed to zero: {text:?}");
        let fit = max_width.expect("axis labels carry a max width");
        assert!(
            text.chars().count() as f32 * 6.0 <= fit + 0.01,
            "label {text:?} overflows its {fit} px box"
        );
    }
}

#[test]
fn chart_settings_esc_closes_once_after_uia_focus_then_invoke() {
    // Real UI Automation sequence: InvokePattern.Invoke on the toolbar Chart settings button is
    // preceded by a Focus request on that base-layer button. The dialog is opened by the Invoke;
    // the stale Focus request must not cycle focus through the modal afterwards.
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);
    assert_eq!(t.app.dialog(), None);
    let button = ids::top_chart_settings();
    assert!(
        t.app
            .dispatch_uia_request(UiaActionRequest::new(button.raw(), UiaAction::Focus))
    );
    assert!(
        t.app
            .dispatch_uia_request(UiaActionRequest::new(button.raw(), UiaAction::Invoke))
    );
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(
        t.app.focused_widget(),
        Some(ids::chart_settings_grid()),
        "post-layout focus must stay on the non-input Show grid toggle"
    );
    t.key(Key::Escape);
    assert_eq!(
        t.app.dialog(),
        None,
        "the first Escape must close Chart settings after opening via UIA"
    );
}
