//! Headless integration tests for the Chart settings dialog (left tabs, colour picker, live
//! preview, OK/Cancel/Reset, persistence) and the chart-experience features from issue #58:
//! candle-close countdown on every timeframe with source clock offset / rollover / fallback
//! states, bottom status strip OHLC + change and the TradingView-style shell layout (top
//! toolbar, left drawing rail, right watchlist).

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
use ochart::chart_settings::{
    BackgroundMode, CandlePartToggle, ChartColorField, ChartSettings, ChartSettingsTab,
    PRESET_COLORS, format_hex_color,
};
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
use ochart_engine::{Chart, ChartTheme, price_ticks};
use ochart_platform::uia::{UiaAction, UiaActionRequest};
use ochart_platform::{Key, Modifiers};
use ochart_render::{Color, DisplayItem, Rect};
use ochart_ui::{Id, SemanticsNode};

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

// ----- tests: left-tab dialog, colour picker, live preview, OK/Cancel/Reset, persistence -

fn select_chart_tab(t: &mut TestApp, tab: ChartSettingsTab) {
    let tab_id = ids::chart_settings_tabs().child(&format!("tab#{}", tab.index()));
    t.click_id(tab_id);
    t.frame();
    assert_eq!(t.app.chart_settings_tab(), Some(tab));
}

fn open_color_picker(t: &mut TestApp, field: ChartColorField) {
    select_chart_tab(t, field.tab());
    t.click_id(ids::chart_color_button(field.key()));
    t.frame();
    assert_eq!(
        t.app.chart_picker().map(|picker| picker.field()),
        Some(field),
        "colour picker opens for {field:?}"
    );
}

fn picker_set_hex(t: &mut TestApp, hex: &str) {
    t.set_text_input(ids::chart_picker_hex_input(), hex);
    t.frame();
}

fn close_color_picker(t: &mut TestApp) {
    t.click_id(ids::chart_picker_done());
    t.frame();
    assert!(t.app.chart_picker().is_none(), "picker closed");
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
}

fn set_color_via_picker(t: &mut TestApp, field: ChartColorField, hex: &str) {
    open_color_picker(t, field);
    picker_set_hex(t, hex);
    assert!(
        t.app.chart_picker_error().is_none(),
        "{field:?} hex {hex} accepted"
    );
    assert_eq!(
        t.app.effective_chart_settings().color(field),
        Some(ochart::chart_settings::parse_hex_color(hex).expect("valid hex")),
        "{field:?} preview from {hex}"
    );
    close_color_picker(t);
}

fn set_numeric_input(t: &mut TestApp, widget: Id, text: &str) {
    let node = t.ensure_node(widget);
    t.click_at(node.bounds.x + 20.0, node.bounds.y + node.bounds.h * 0.5);
    t.frame();
    t.key_mods(Key::Char('a'), ctrl());
    t.type_text(text);
    t.key(Key::Enter);
    t.frame();
}

fn is_checked(t: &TestApp, widget: Id) -> bool {
    t.node(widget)
        .expect("control present")
        .state
        .contains(ochart_ui::StateFlags::CHECKED)
}

#[test]
fn chart_settings_dialog_covers_tabs_controls_and_entries() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 300);

    let button = t.ensure_node(ids::top_chart_settings());
    assert_eq!(button.name, "Chart settings");
    assert_eq!(button.role, ochart_ui::Role::Button);
    t.click_id(ids::top_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    // Post-layout initial focus is the vertical tab list (a non-input control), so the first
    // Escape closes the dialog instead of reverting a text field.
    assert_eq!(
        t.app.focused_widget(),
        Some(ids::chart_settings_tabs()),
        "Chart settings must open with focus on the left tab list after layout"
    );
    assert_eq!(t.app.chart_settings_tab(), Some(ChartSettingsTab::Symbol));

    // The left tab list exposes a TabList with four Tab children in display order; the first
    // (Symbol) is selected initially.
    let tabs = t.ensure_node(ids::chart_settings_tabs());
    assert_eq!(tabs.role, ochart_ui::Role::TabList);
    assert_eq!(
        tabs.children
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Symbol", "Status line", "Scales and lines", "Canvas"]
    );
    for child in &tabs.children {
        assert_eq!(child.role, ochart_ui::Role::Tab);
        assert!(child.state.contains(ochart_ui::StateFlags::FOCUSABLE));
    }
    assert!(
        tabs.children[0]
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    assert!(
        !tabs.children[1]
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    let tab_x = tabs.children[0].bounds.x;
    for pair in tabs.children.windows(2) {
        assert!(
            pair[1].bounds.y > pair[0].bounds.y + 20.0,
            "tabs stack vertically: {:?} / {:?}",
            pair[0].bounds,
            pair[1].bounds
        );
        assert!((pair[1].bounds.x - tab_x).abs() < 0.5);
    }

    // Symbol tab: six candle colour buttons (opened through the colour picker) and six
    // visibility checkboxes.
    let text = t.semantics_text();
    for needle in [
        "Chart settings",
        "Reset defaults",
        "Cancel",
        "OK",
        "Candles",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in dialog semantics"
        );
    }
    for toggle in CandlePartToggle::ALL {
        let widget = match toggle {
            CandlePartToggle::BodyUp => ids::chart_settings_body_up(),
            CandlePartToggle::BodyDown => ids::chart_settings_body_down(),
            CandlePartToggle::BorderUp => ids::chart_settings_border_up(),
            CandlePartToggle::BorderDown => ids::chart_settings_border_down(),
            CandlePartToggle::WickUp => ids::chart_settings_wick_up(),
            CandlePartToggle::WickDown => ids::chart_settings_wick_down(),
        };
        let node = t.ensure_node(widget);
        assert_eq!(node.role, ochart_ui::Role::CheckBox);
        assert_eq!(node.name, toggle.label());
        assert!(
            node.state.contains(ochart_ui::StateFlags::CHECKED),
            "{toggle:?} defaults on"
        );
        let field = toggle.field();
        let colour = t.ensure_node(ids::chart_color_button(field.key()));
        assert_eq!(colour.role, ochart_ui::Role::Button);
        assert_eq!(
            colour.name,
            format_hex_color(ChartSettings::default().resolved_color(field, &ChartTheme::dark())),
            "colour button shows the resolved theme default hex"
        );
        assert!(
            text.contains(toggle.field().label()),
            "missing Symbol tab label for {toggle:?}"
        );
    }

    // Status line tab: only the status OHLC switch and the display timezone.
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    let status_toggle = t.ensure_node(ids::chart_settings_status_ohlc());
    assert_eq!(status_toggle.role, ochart_ui::Role::CheckBox);
    assert!(status_toggle.state.contains(ochart_ui::StateFlags::CHECKED));
    let timezone = t.ensure_node(ids::chart_settings_timezone());
    assert_eq!(timezone.role, ochart_ui::Role::ComboBox);
    assert_eq!(timezone.value.as_deref(), Some("UTC"));
    let text = t.semantics_text();
    for needle in [
        "Status line",
        "Display timezone",
        "Show status line OHLC and change",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} on Status line tab: {text}"
        );
    }
    assert!(t.node(ids::chart_settings_grid()).is_none());
    assert!(t.node(ids::chart_settings_watermark_text()).is_none());

    // Scales and lines tab: scales, axis text, last-price line, countdown and crosshair.
    select_chart_tab(&mut t, ChartSettingsTab::ScalesAndLines);
    for toggle in [
        ids::chart_settings_price_scale(),
        ids::chart_settings_time_scale(),
        ids::chart_settings_price_line(),
        ids::chart_settings_countdown(),
        ids::chart_settings_crosshair(),
    ] {
        let node = t.ensure_node(toggle);
        assert_eq!(node.role, ochart_ui::Role::CheckBox);
        assert!(node.state.contains(ochart_ui::StateFlags::CHECKED));
    }
    for field in [
        ChartColorField::AxisText,
        ChartColorField::PriceLine,
        ChartColorField::Crosshair,
    ] {
        let node = t.ensure_node(ids::chart_color_button(field.key()));
        assert_eq!(node.role, ochart_ui::Role::Button);
        assert_eq!(field.tab(), ChartSettingsTab::ScalesAndLines);
    }
    let text = t.semantics_text();
    for needle in [
        "Scales",
        "Show price scale",
        "Show time scale",
        "Show last-price line",
        "Show countdown",
        "Show crosshair",
        "Axis text colour",
        "Price line colour",
        "Crosshair colour",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} on Scales and lines tab"
        );
    }

    // Canvas tab: background, grid and watermark.
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    assert_eq!(
        t.ensure_node(ids::chart_settings_bg_mode()).role,
        ochart_ui::Role::ComboBox
    );
    assert_eq!(
        t.ensure_node(ids::chart_settings_grid()).role,
        ochart_ui::Role::CheckBox
    );
    assert_eq!(
        t.ensure_node(ids::chart_settings_watermark_visible()).role,
        ochart_ui::Role::CheckBox
    );
    assert!(!is_checked(&t, ids::chart_settings_watermark_visible()));
    assert_eq!(
        t.ensure_node(ids::chart_settings_watermark_text()).role,
        ochart_ui::Role::TextInput
    );
    for field in [
        ChartColorField::Background,
        ChartColorField::GradientTop,
        ChartColorField::GradientBottom,
        ChartColorField::Grid,
        ChartColorField::Watermark,
    ] {
        assert_eq!(field.tab(), ChartSettingsTab::Canvas);
        assert_eq!(
            t.ensure_node(ids::chart_color_button(field.key())).role,
            ochart_ui::Role::Button
        );
    }
    let text = t.semantics_text();
    for needle in [
        "Background mode",
        "Background (solid)",
        "Gradient top",
        "Gradient bottom",
        "Grid colour",
        "Watermark text",
        "Watermark colour",
        "Show grid",
        "Show watermark",
        "Reset defaults",
        "Cancel",
        "OK",
    ] {
        assert!(text.contains(needle), "missing {needle:?} on Canvas tab");
    }
    let selected = t.ensure_node(ids::chart_settings_tabs());
    assert!(
        selected.children[3]
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );

    // Dialog and footer fit 1440x900 without scrolling.
    for footer in [
        ids::chart_settings_reset(),
        ids::chart_settings_cancel(),
        ids::chart_settings_ok(),
    ] {
        let node = t.ensure_node(footer);
        assert_eq!(node.role, ochart_ui::Role::Button);
        assert!(node.bounds.w > 0.0 && node.bounds.h > 0.0);
    }
    let modal = t.ensure_node(ids::dlg_chart_settings());
    assert!(modal.bounds.x >= 0.0 && modal.bounds.right() <= 1440.0);
    assert!(modal.bounds.y >= 0.0 && modal.bounds.bottom() <= 900.0);
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    t.click_id(ids::chart_settings_cancel());
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_dialog().is_none());

    // Settings dialog entry button opens the same tabbed dialog; Esc cancels/closes.
    t.click_id(ids::top_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    t.click_id(ids::settings_chart_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_tabs()));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_dialog().is_none());

    // Command palette entry "chart settings".
    t.key_mods(Key::Char('k'), ctrl());
    assert!(t.output().palette_open);
    t.type_text("chart settings");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_tabs()));
    t.key(Key::Escape);
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.run_command(CMD_CHART_SETTINGS));
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::chart_settings_tabs()));

    // At 1024x640 every tab fits inside the window with the footer (Reset/Cancel/OK) visible
    // without scrolling, and the modal never exceeds the window horizontally or vertically.
    t.app.set_viewport(1024, 640, 1.0);
    t.frame();
    for tab in ChartSettingsTab::ALL {
        select_chart_tab(&mut t, tab);
        let modal = t.ensure_node(ids::dlg_chart_settings());
        // Zero body scroll: the tab list starts at the body top (modal top + 52 DIP header).
        // Any positive modal scroll offset would shift the whole body up under the header.
        let tabs = t.ensure_node(ids::chart_settings_tabs());
        assert!(
            tabs.bounds.y >= modal.bounds.y + 52.0 - 0.5,
            "{tab:?}: modal body scrolled (tabs y {} < body top {})",
            tabs.bounds.y,
            modal.bounds.y + 52.0
        );
        assert!(modal.bounds.x >= 0.0, "{tab:?}: modal x {}", modal.bounds.x);
        assert!(
            modal.bounds.right() <= 1024.5,
            "{tab:?}: modal right {} wider than 1024",
            modal.bounds.right()
        );
        assert!(modal.bounds.y >= 0.0, "{tab:?}: modal y {}", modal.bounds.y);
        assert!(
            modal.bounds.bottom() <= 640.5,
            "{tab:?}: modal bottom {} below 640",
            modal.bounds.bottom()
        );
        for button_id in [
            ids::chart_settings_reset(),
            ids::chart_settings_cancel(),
            ids::chart_settings_ok(),
        ] {
            let button = t.ensure_node(button_id);
            assert!(
                button.bounds.y >= modal.bounds.y
                    && button.bounds.bottom() <= modal.bounds.bottom() + 0.5,
                "{tab:?}: footer button {button_id} {:?} outside modal {:?}",
                button.bounds,
                modal.bounds
            );
        }
    }
    t.click_id(ids::chart_settings_cancel());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn chart_settings_every_control_previews_live_and_ok_commits_without_resetting_state() {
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

    // ---- Symbol tab: six colours through the colour picker and six part switches ----------
    let mut colors = Vec::new();
    for (index, field) in ChartColorField::ALL.iter().copied().enumerate() {
        let color = Color::rgb(
            0x18 + (index as u8) * 13,
            0x30 + (index as u8) * 9,
            0x48 + (index as u8) * 5,
        );
        colors.push((field, color));
        let hex = format_hex_color(color);
        set_color_via_picker(&mut t, field, &hex);
        assert_eq!(
            t.app.effective_chart_settings().color(field),
            Some(color),
            "{field:?} previewed from {hex}"
        );
        assert_eq!(
            t.app.chart_settings().color(field),
            None,
            "{field:?} is only a preview before OK"
        );
    }
    let color_of = |field: ChartColorField| colors.iter().find(|(f, _)| *f == field).unwrap().1;
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.candle_body_up,
        color_of(ChartColorField::BodyUp)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.candle_body_down,
        color_of(ChartColorField::BodyDown)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.candle_border_up,
        color_of(ChartColorField::BorderUp)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.candle_border_down,
        color_of(ChartColorField::BorderDown)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.wick_up,
        color_of(ChartColorField::WickUp)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.wick_down,
        color_of(ChartColorField::WickDown)
    );
    let solid_bg = color_of(ChartColorField::Background);
    assert_eq!(t.app.pane_chart(0).unwrap().theme.pane_background, solid_bg);
    assert_eq!(t.app.pane_chart(0).unwrap().theme.background, solid_bg);
    assert!(chart_has_fill(t.app.pane_chart(0).unwrap(), solid_bg));
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.grid_color,
        Some(color_of(ChartColorField::Grid))
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.crosshair,
        color_of(ChartColorField::Crosshair)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.axis_text_color(),
        color_of(ChartColorField::AxisText)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.price_line_color,
        Some(color_of(ChartColorField::PriceLine))
    );

    // Candle part visibility: every one of the six switches previews through the engine theme
    // and the display list (body hides the rectangle, border hides the outline, wick hides the
    // line) without touching the committed settings.
    let body_up = color_of(ChartColorField::BodyUp);
    let body_down = color_of(ChartColorField::BodyDown);
    let border_up = color_of(ChartColorField::BorderUp);
    let border_down = color_of(ChartColorField::BorderDown);
    let wick_up = color_of(ChartColorField::WickUp);
    let wick_down = color_of(ChartColorField::WickDown);
    let has_body = |t: &TestApp, fill: Color, border: Color| {
        t.app
            .pane_chart(0)
            .unwrap()
            .build_display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Rect { fill: Some(f), border: Some(b), .. } if *f == fill && b.color == border))
    };
    let has_outline = |t: &TestApp, border: Color| {
        t.app
            .pane_chart(0)
            .unwrap()
            .build_display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Rect { fill: None, border: Some(b), .. } if b.color == border))
    };
    let has_borderless_fill = |t: &TestApp, fill: Color| {
        t.app
            .pane_chart(0)
            .unwrap()
            .build_display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Rect { fill: Some(f), border: None, .. } if *f == fill))
    };
    assert!(has_body(&t, body_up, border_up));
    assert!(has_body(&t, body_down, border_down));
    let parts = t.app.pane_chart(0).unwrap().theme.candle_parts;
    assert!(
        parts.body_up
            && parts.body_down
            && parts.border_up
            && parts.border_down
            && parts.wick_up
            && parts.wick_down
    );

    // The last picker edit left the Canvas tab active; return to Symbol for the part switches.
    select_chart_tab(&mut t, ChartSettingsTab::Symbol);
    // Hide bullish body: outline-only rect remains, wick stays, bearish body untouched.
    t.click_id(ids::chart_settings_body_up());
    assert!(!t.app.effective_chart_settings().show_body_up);
    assert!(t.app.chart_settings().show_body_up, "committed unchanged");
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.candle_parts.body_up);
    assert!(!has_body(&t, body_up, border_up));
    assert!(has_outline(&t, border_up));
    assert!(has_body(&t, body_down, border_down));
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_up));
    t.click_id(ids::chart_settings_body_up());
    assert!(t.app.effective_chart_settings().show_body_up);
    t.frame();
    assert!(has_body(&t, body_up, border_up));

    // Hide bearish body.
    t.click_id(ids::chart_settings_body_down());
    assert!(!t.app.effective_chart_settings().show_body_down);
    t.frame();
    assert!(!has_body(&t, body_down, border_down));
    assert!(has_outline(&t, border_down));
    assert!(has_body(&t, body_up, border_up));
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_down));
    t.click_id(ids::chart_settings_body_down());
    t.frame();
    assert!(has_body(&t, body_down, border_down));

    // Hide bullish border: filled rect without outline remains, wick stays.
    t.click_id(ids::chart_settings_border_up());
    assert!(!t.app.effective_chart_settings().show_border_up);
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.candle_parts.border_up);
    assert!(has_borderless_fill(&t, body_up));
    assert!(!has_body(&t, body_up, border_up));
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_up));
    t.click_id(ids::chart_settings_border_up());
    t.frame();

    // Hide bearish border.
    t.click_id(ids::chart_settings_border_down());
    t.frame();
    assert!(has_borderless_fill(&t, body_down));
    assert!(!has_body(&t, body_down, border_down));
    t.click_id(ids::chart_settings_border_down());
    t.frame();

    // Hide each wick.
    t.click_id(ids::chart_settings_wick_up());
    t.frame();
    assert!(!t.app.effective_chart_settings().show_wick_up);
    assert!(!t.app.pane_chart(0).unwrap().theme.candle_parts.wick_up);
    assert!(!chart_has_line(t.app.pane_chart(0).unwrap(), wick_up));
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_down));
    assert!(has_body(&t, body_up, border_up));
    t.click_id(ids::chart_settings_wick_up());
    t.frame();
    t.click_id(ids::chart_settings_wick_down());
    t.frame();
    assert!(!chart_has_line(t.app.pane_chart(0).unwrap(), wick_down));
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_up));
    t.click_id(ids::chart_settings_wick_down());
    t.frame();
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), wick_down));

    // ---- Canvas tab: background, grid, watermark ------------------------------------------
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    let top = color_of(ChartColorField::GradientTop);
    let bottom = color_of(ChartColorField::GradientBottom);
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    assert_eq!(
        t.app.effective_chart_settings().background_mode,
        BackgroundMode::Gradient
    );
    assert_eq!(
        t.app.chart_settings().background_mode,
        BackgroundMode::Solid
    );
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.theme.pane_gradient, Some((top, bottom)));
    let plot = chart.layout().plots[0].main_plot;
    let items = chart.build_display_list().items;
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
        assert_eq!(
            *fill,
            top.lerp(bottom, index as f32 / last_index),
            "band {index}"
        );
    }
    t.choose_dropdown(ids::chart_settings_bg_mode(), 0);
    assert_eq!(
        t.app.effective_chart_settings().background_mode,
        BackgroundMode::Solid
    );
    t.frame();
    assert_eq!(t.app.pane_chart(0).unwrap().theme.pane_gradient, None);
    assert_eq!(t.app.pane_chart(0).unwrap().theme.pane_background, solid_bg);
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().theme.pane_gradient.is_some());

    // Grid toggle previews immediately; committed stays true until OK.
    let grid_color = color_of(ChartColorField::Grid);
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));
    t.click_id(ids::chart_settings_grid());
    assert!(!t.app.effective_chart_settings().show_grid);
    assert!(t.app.chart_settings().show_grid);
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.show_grid);
    assert!(!chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));
    t.click_id(ids::chart_settings_grid());
    t.frame();
    assert!(chart_has_line(t.app.pane_chart(0).unwrap(), grid_color));

    // Watermark toggle, text and colour.
    assert!(t.app.pane_chart(0).unwrap().watermark.is_none());
    t.click_id(ids::chart_settings_watermark_visible());
    assert!(t.app.effective_chart_settings().show_watermark);
    assert!(!t.app.chart_settings().show_watermark);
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
    assert_eq!(t.app.effective_chart_settings().watermark_text, "My Chart");
    assert_eq!(t.app.chart_settings().watermark_text, "OCHART");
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

    // ---- Scales and lines tab ------------------------------------------------------------
    select_chart_tab(&mut t, ChartSettingsTab::ScalesAndLines);
    let axis_color = color_of(ChartColorField::AxisText);
    let tinted = t
        .app
        .pane_chart(0)
        .unwrap()
        .build_display_list()
        .items
        .iter()
        .any(|item| matches!(item, DisplayItem::Text { color, .. } if *color == axis_color));
    assert!(tinted, "axis tick labels use the previewed override colour");

    t.click_id(ids::chart_settings_crosshair());
    assert!(!t.app.effective_chart_settings().show_crosshair);
    assert!(t.app.chart_settings().show_crosshair);
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.show_crosshair);
    t.click_id(ids::chart_settings_crosshair());
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().theme.show_crosshair);

    let price_color = color_of(ChartColorField::PriceLine);
    let tags = tag_rects(t.app.pane_chart(0).unwrap());
    assert!(tags.iter().any(|(_, fill)| *fill == Some(price_color)));
    assert!(t.app.pane_countdown_ms(0).is_some());
    t.click_id(ids::chart_settings_price_line());
    assert!(!t.app.effective_chart_settings().show_price_line);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(tag_rects(t.app.pane_chart(0).unwrap()).is_empty());
    t.click_id(ids::chart_settings_price_line());
    t.frame();
    assert!(t.app.pane_countdown_ms(0).is_some());
    assert!(!tag_rects(t.app.pane_chart(0).unwrap()).is_empty());

    t.click_id(ids::chart_settings_countdown());
    assert!(!t.app.effective_chart_settings().show_countdown);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    t.click_id(ids::chart_settings_countdown());
    t.frame();
    assert!(t.app.pane_countdown_ms(0).is_some());

    t.click_id(ids::chart_settings_price_scale());
    assert!(!t.app.effective_chart_settings().show_price_scale);
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.show_price_axis);
    t.click_id(ids::chart_settings_price_scale());
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().theme.show_price_axis);
    t.click_id(ids::chart_settings_time_scale());
    assert!(!t.app.effective_chart_settings().show_time_scale);
    t.frame();
    assert!(!t.app.pane_chart(0).unwrap().theme.show_time_axis);
    t.click_id(ids::chart_settings_time_scale());
    t.frame();
    assert!(t.app.pane_chart(0).unwrap().theme.show_time_axis);

    // ---- Status line tab: OHLC toggle and display timezone preview -----------------------
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    let zones = ochart_core::civil::TimeZone::available();
    let ny = zones
        .iter()
        .position(|zone| *zone == "America/New_York")
        .expect("New York zone");
    t.choose_dropdown(ids::chart_settings_timezone(), ny);
    t.frame();
    assert_eq!(t.app.effective_timezone(), "America/New_York");
    assert_eq!(t.app.settings().timezone, "UTC", "timezone is preview only");
    assert_eq!(t.app.pane_chart(0).unwrap().timezone, "America/New_York");
    // Status OHLC: off previews (status line behind the modal) and stays off for OK.
    t.click_id(ids::chart_settings_status_ohlc());
    assert!(!t.app.effective_chart_settings().show_status_ohlc);
    assert!(t.app.chart_settings().show_status_ohlc);
    t.frame();

    // View, drawings, studies, selection and scales were never reset by any preview edit.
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

    // OK commits the preview: the committed settings and timezone now equal the preview and the
    // dialog closes.
    let expected = t.app.effective_chart_settings().clone();
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    assert!(t.app.chart_dialog().unwrap().is_modified());
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_dialog().is_none());
    assert_eq!(*t.app.chart_settings(), expected);
    assert_eq!(t.app.settings().timezone, "America/New_York");
    assert_eq!(t.app.effective_timezone(), "America/New_York");

    // After OK the chart keeps the custom style and state; status OHLC is hidden.
    t.mouse_move(4.0, 4.0);
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.snapshot_drawings(), before_drawings);
    assert_eq!(chart.selection, before_selection);
    assert_eq!(chart.panes[0].time_scale, before_scale);
    assert_eq!(chart.panes[0].price_scale, before_price_scale);
    assert_eq!(t.app.pane_studies(0)[0].status, StudyStatus::Ready);
    assert!(chart.theme.show_grid && chart.theme.show_crosshair);
    assert_eq!(chart.theme.candle_body_up, body_up);
    assert_eq!(chart.theme.pane_gradient, Some((top, bottom)));
    assert_eq!(
        chart.watermark.as_ref().map(|w| w.text.as_str()),
        Some("My Chart")
    );
    let ohlc = pane_decimals_series(chart);
    let last = chart.panes[0].series.last_sample().unwrap();
    let expected_ohlc_text = expected_ohlc(last.open, last.high, last.low, last.close, ohlc);
    let status = status_strip_text(&mut t);
    assert!(
        !status.contains(&expected_ohlc_text) && !status.contains(" H "),
        "status OHLC hidden after OK: {status}"
    );

    // Reopen: controls reflect the committed settings (status OHLC unchecked, NY selected);
    // turning status OHLC on and confirming shows it again.
    t.click_id(ids::top_chart_settings());
    t.frame();
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    assert!(!is_checked(&t, ids::chart_settings_status_ohlc()));
    assert_eq!(
        t.ensure_node(ids::chart_settings_timezone())
            .value
            .as_deref(),
        Some("America/New_York")
    );
    t.click_id(ids::chart_settings_status_ohlc());
    t.click_id(ids::chart_settings_ok());
    t.mouse_move(4.0, 4.0);
    t.frame();
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&expected_ohlc_text),
        "status OHLC restored after OK: {status}"
    );
}

#[test]
fn chart_settings_colour_picker_presets_hex_opacity_theme_default_and_keyboard() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    t.click_id(ids::top_chart_settings());
    t.frame();
    open_color_picker(&mut t, ChartColorField::Grid);

    // The picker is a nested modal on top of the dialog and opens focused on the first preset.
    let picker_modal = t.ensure_node(ids::dlg_chart_color_picker());
    assert!(picker_modal.bounds.right() <= 1440.0 && picker_modal.bounds.bottom() <= 900.0);
    assert_eq!(
        t.app.focused_widget(),
        Some(ids::chart_picker_preset(0)),
        "picker opens with focus on the first preset swatch"
    );
    let text = t.semantics_text();
    for needle in [
        "Colour: Grid colour",
        "Presets",
        "Current",
        "Hex",
        "Opacity",
        "Use theme default",
        "Done",
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in picker semantics: {text}"
        );
    }
    for (index, preset) in PRESET_COLORS.iter().copied().enumerate() {
        let node = t.ensure_node(ids::chart_picker_preset(index));
        assert_eq!(node.role, ochart_ui::Role::Button);
        assert_eq!(node.name, format_hex_color(preset));
    }
    // Default state: no override, hex shows the dark grid_major, preset 2 (its colour) selected.
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#2C3B4C"));
    assert_eq!(t.app.chart_picker_opacity(), Some(100.0));
    assert_eq!(
        t.ensure_node(ids::chart_picker_hex_input())
            .value
            .as_deref(),
        Some("#2C3B4C")
    );
    assert_eq!(
        t.ensure_node(ids::chart_picker_opacity_input())
            .value
            .as_deref(),
        Some("100")
    );
    let slider = t.ensure_node(ids::chart_picker_opacity_slider());
    assert_eq!(slider.role, ochart_ui::Role::Slider);
    assert_eq!(slider.name, "Opacity");
    assert!(
        t.semantics_text().contains("#2C3B4C (theme default)"),
        "picker shows the theme default marker"
    );
    assert!(
        t.ensure_node(ids::chart_picker_preset(2))
            .state
            .contains(ochart_ui::StateFlags::SELECTED),
        "theme default colour highlights its preset"
    );
    assert!(
        !t.ensure_node(ids::chart_picker_preset(12))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );

    // Clicking a preset previews it immediately (not committed) and syncs hex/selection.
    t.click_id(ids::chart_picker_preset(12));
    t.frame();
    let preset12 = Color::rgb(0x2F, 0xBF, 0x8F);
    assert_eq!(PRESET_COLORS[12], preset12);
    assert_eq!(t.app.effective_chart_settings().grid_color, Some(preset12));
    assert_eq!(t.app.chart_settings().grid_color, None, "preview only");
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.grid_color,
        Some(preset12)
    );
    assert_eq!(
        t.ensure_node(ids::chart_picker_hex_input())
            .value
            .as_deref(),
        Some("#2FBF8F")
    );
    assert!(t.semantics_text().contains("#2FBF8F"));
    assert!(!t.semantics_text().contains("#2FBF8F (theme default)"));
    assert!(
        t.ensure_node(ids::chart_picker_preset(12))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    assert!(
        !t.ensure_node(ids::chart_picker_preset(2))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );

    // Valid hex with alpha applies immediately and syncs the opacity percentage.
    picker_set_hex(&mut t, "#11223380");
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x11, 0x22, 0x33, 0x80))
    );
    assert_eq!(t.app.chart_picker_error(), None);
    assert_eq!(t.app.chart_picker_opacity(), Some(50.0));
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#11223380"));
    assert_eq!(
        t.ensure_node(ids::chart_picker_opacity_input())
            .value
            .as_deref(),
        Some("50")
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().theme.grid_color,
        Some(Color::rgba(0x11, 0x22, 0x33, 0x80))
    );

    // Invalid hex shows a visible error, keeps the draft and never changes the preview.
    for bad in ["#12", "not-a-colour", "#GGGGGG", "#1234567"] {
        picker_set_hex(&mut t, bad);
        assert_eq!(
            t.app.effective_chart_settings().grid_color,
            Some(Color::rgba(0x11, 0x22, 0x33, 0x80)),
            "{bad} must not apply"
        );
        assert_eq!(t.app.chart_picker_hex_draft(), Some(bad));
        let error = t.app.chart_picker_error().expect("hex error").to_owned();
        assert!(error.starts_with("Invalid colour"), "{bad}: {error}");
        assert!(
            t.semantics_text().contains("Invalid colour"),
            "validation message shown for {bad}"
        );
        assert_eq!(
            t.ensure_node(ids::chart_picker_hex_input())
                .value
                .as_deref(),
            Some(bad)
        );
    }
    // A valid value clears the error and applies.
    picker_set_hex(&mut t, "#445566");
    assert_eq!(t.app.chart_picker_error(), None);
    assert!(!t.semantics_text().contains("Invalid colour"));
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgb(0x44, 0x55, 0x66))
    );
    assert_eq!(t.app.chart_picker_opacity(), Some(100.0));

    // Opacity numeric input: 50% -> alpha 0x80, hex resynced, preview updated.
    set_numeric_input(&mut t, ids::chart_picker_opacity_input(), "50");
    assert_eq!(t.app.chart_picker_opacity(), Some(50.0));
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x44, 0x55, 0x66, 0x80))
    );
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#44556680"));
    assert_eq!(
        t.ensure_node(ids::chart_picker_hex_input())
            .value
            .as_deref(),
        Some("#44556680")
    );

    // Presets keep the current opacity.
    t.click_id(ids::chart_picker_preset(13));
    t.frame();
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x0B, 0x7C, 0x57, 0x80))
    );
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#0B7C5780"));

    // Opacity slider: mouse to the far right, then keyboard Home/End/Left (1% steps).
    let slider = t.ensure_node(ids::chart_picker_opacity_slider());
    t.click_at(
        slider.bounds.right() - 6.0,
        slider.bounds.y + slider.bounds.h * 0.5,
    );
    t.frame();
    let opacity = t.app.chart_picker_opacity().expect("opacity");
    assert!(
        (90.0..=100.0).contains(&opacity),
        "mouse near the right end sets a high opacity: {opacity}"
    );
    assert_eq!(opacity, opacity.round(), "opacity is a whole percentage");
    let alpha = ((opacity * 255.0) / 100.0).round() as u8;
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x0B, 0x7C, 0x57, alpha))
    );
    assert_eq!(
        t.app.focused_widget(),
        Some(ids::chart_picker_opacity_slider())
    );
    t.key(Key::Home);
    t.frame();
    assert_eq!(t.app.chart_picker_opacity(), Some(0.0));
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x0B, 0x7C, 0x57, 0x00))
    );
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#0B7C5700"));
    t.key(Key::End);
    t.frame();
    assert_eq!(t.app.chart_picker_opacity(), Some(100.0));
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgb(0x0B, 0x7C, 0x57))
    );
    t.key(Key::Left);
    t.frame();
    assert_eq!(t.app.chart_picker_opacity(), Some(99.0));
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#0B7C57FC"));
    assert_eq!(
        t.app.effective_chart_settings().grid_color,
        Some(Color::rgba(0x0B, 0x7C, 0x57, 0xFC))
    );

    // Use theme default clears the override and shows the theme colour/opacity again.
    t.click_id(ids::chart_picker_default());
    t.frame();
    assert_eq!(t.app.effective_chart_settings().grid_color, None);
    assert!(t.app.chart_picker().unwrap().using_default());
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#2C3B4C"));
    assert_eq!(t.app.chart_picker_opacity(), Some(100.0));
    assert_eq!(t.app.pane_chart(0).unwrap().theme.grid_color, None);
    assert!(t.semantics_text().contains("#2C3B4C (theme default)"));

    // Keyboard: Tab moves to preset 1 and Space activates it; Done returns to the dialog
    // keeping the previewed colour; the dialog itself is still open.
    t.click_id(ids::chart_picker_preset(0));
    t.frame();
    t.key(Key::Tab);
    assert_eq!(t.app.focused_widget(), Some(ids::chart_picker_preset(1)));
    t.key(Key::Space);
    t.frame();
    let preset1 = PRESET_COLORS[1];
    assert_eq!(t.app.effective_chart_settings().grid_color, Some(preset1));
    close_color_picker(&mut t);
    assert_eq!(t.app.effective_chart_settings().grid_color, Some(preset1));
    // The colour row button shows the previewed colour.
    assert_eq!(
        t.ensure_node(ids::chart_color_button("grid")).name,
        format_hex_color(preset1)
    );

    // Reopen and press Esc: only the picker closes (Done/Esc keep the previewed colour) and
    // the Chart settings dialog stays open.
    open_color_picker(&mut t, ChartColorField::Grid);
    assert_eq!(
        t.app.chart_picker_hex_draft(),
        Some(format_hex_color(preset1).as_str())
    );
    t.key(Key::Escape);
    t.frame();
    assert!(t.app.chart_picker().is_none(), "Esc closes only the picker");
    assert_eq!(t.app.dialog(), Some(Dialog::ChartSettings));
    assert_eq!(t.app.effective_chart_settings().grid_color, Some(preset1));

    // Cancel on the dialog still discards everything previewed through the picker.
    t.click_id(ids::chart_settings_cancel());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    assert_eq!(t.app.pane_chart(0).unwrap().theme.grid_color, None);
}

#[test]
fn chart_settings_picker_effective_default_follows_background_and_gradient_top() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    t.click_id(ids::top_chart_settings());
    t.frame();

    // Canvas -> Background (solid) #2FBF8F through the picker.
    set_color_via_picker(&mut t, ChartColorField::Background, "#2FBF8F");
    // The Symbol row Candle body up shows the resolved background, and its picker agrees:
    // Current #2FBF8F (theme default), hex #2FBF8F, preset 12 highlighted (not preset 0).
    select_chart_tab(&mut t, ChartSettingsTab::Symbol);
    assert_eq!(
        t.ensure_node(ids::chart_color_button("body_up")).name,
        "#2FBF8F"
    );
    open_color_picker(&mut t, ChartColorField::BodyUp);
    assert!(t.app.chart_picker().unwrap().using_default());
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#2FBF8F"));
    assert_eq!(t.app.chart_picker_opacity(), Some(100.0));
    assert!(t.semantics_text().contains("#2FBF8F (theme default)"));
    assert!(
        t.ensure_node(ids::chart_picker_preset(12))
            .state
            .contains(ochart_ui::StateFlags::SELECTED),
        "the effective background colour highlights its preset"
    );
    assert!(
        !t.ensure_node(ids::chart_picker_preset(0))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    // Use theme default keeps the effective default (#2FBF8F) in the picker and the row.
    t.click_id(ids::chart_picker_default());
    t.frame();
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#2FBF8F"));
    assert!(t.app.chart_picker().unwrap().using_default());
    assert_eq!(
        t.app
            .effective_chart_settings()
            .resolved_color(ChartColorField::BodyUp, &ChartTheme::dark()),
        Color::rgb(0x2F, 0xBF, 0x8F)
    );
    close_color_picker(&mut t);
    assert_eq!(
        t.ensure_node(ids::chart_color_button("body_up")).name,
        "#2FBF8F"
    );

    // Gradient mode: Gradient top falls back to the Background override too.
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    t.frame();
    assert_eq!(
        t.ensure_node(ids::chart_color_button("gradient_top")).name,
        "#2FBF8F"
    );
    open_color_picker(&mut t, ChartColorField::GradientTop);
    assert!(t.app.chart_picker().unwrap().using_default());
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#2FBF8F"));
    assert!(t.semantics_text().contains("#2FBF8F (theme default)"));
    assert!(
        t.ensure_node(ids::chart_picker_preset(12))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    close_color_picker(&mut t);

    // Set Gradient top explicitly (#A1B2C3): the Gradient top row shows it and Candle body up
    // resolves to it as well; its picker Current/hex follow the new effective default.
    set_color_via_picker(&mut t, ChartColorField::GradientTop, "#A1B2C3");
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    assert_eq!(
        t.ensure_node(ids::chart_color_button("gradient_top")).name,
        "#A1B2C3"
    );
    select_chart_tab(&mut t, ChartSettingsTab::Symbol);
    assert_eq!(
        t.ensure_node(ids::chart_color_button("body_up")).name,
        "#A1B2C3"
    );
    open_color_picker(&mut t, ChartColorField::BodyUp);
    assert!(t.app.chart_picker().unwrap().using_default());
    assert_eq!(t.app.chart_picker_hex_draft(), Some("#A1B2C3"));
    assert!(t.semantics_text().contains("#A1B2C3 (theme default)"));
    assert!(
        !t.ensure_node(ids::chart_picker_preset(12))
            .state
            .contains(ochart_ui::StateFlags::SELECTED)
    );
    close_color_picker(&mut t);

    // Cancel discards every preview edit (background and gradient top overrides included).
    t.click_id(ids::chart_settings_cancel());
    t.frame();
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    assert_eq!(
        t.app
            .effective_chart_settings()
            .resolved_color(ChartColorField::BodyUp, &ChartTheme::dark()),
        ChartTheme::dark().pane_background
    );
}

#[test]
fn chart_settings_cancel_esc_revert_and_reset_defaults_preview_then_commit() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);

    let edit_everything = |t: &mut TestApp| {
        t.click_id(ids::top_chart_settings());
        t.frame();
        set_color_via_picker(t, ChartColorField::Grid, "#123456");
        set_color_via_picker(t, ChartColorField::BodyUp, "#654321");
        t.click_id(ids::chart_settings_body_up());
        select_chart_tab(t, ChartSettingsTab::Canvas);
        t.click_id(ids::chart_settings_grid());
        t.click_id(ids::chart_settings_watermark_visible());
        t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
        select_chart_tab(t, ChartSettingsTab::StatusLine);
        t.click_id(ids::chart_settings_status_ohlc());
        let zones = ochart_core::civil::TimeZone::available();
        let ny = zones
            .iter()
            .position(|zone| *zone == "America/New_York")
            .expect("New York zone");
        t.choose_dropdown(ids::chart_settings_timezone(), ny);
        t.frame();
        assert!(t.app.chart_dialog().unwrap().is_modified());
        assert_eq!(*t.app.chart_settings(), ChartSettings::default());
        assert!(!t.app.effective_chart_settings().show_grid);
        assert!(!t.app.effective_chart_settings().show_body_up);
        assert!(t.app.effective_chart_settings().show_watermark);
        assert_eq!(
            t.app.effective_chart_settings().grid_color,
            Some(Color::rgb(0x12, 0x34, 0x56))
        );
        assert_eq!(t.app.effective_timezone(), "America/New_York");
        assert!(!t.app.pane_chart(0).unwrap().theme.candle_parts.body_up);
        assert!(t.app.pane_chart(0).unwrap().theme.pane_gradient.is_some());
        assert!(t.app.pane_chart(0).unwrap().watermark.is_some());
    };
    let assert_default_look = |t: &mut TestApp| {
        t.frame();
        assert_eq!(*t.app.chart_settings(), ChartSettings::default());
        assert_eq!(t.app.effective_chart_settings(), &ChartSettings::default());
        assert_eq!(t.app.effective_timezone(), "UTC");
        let chart = t.app.pane_chart(0).unwrap();
        assert_eq!(chart.theme.candle_body_up, Color::TRANSPARENT);
        assert_eq!(chart.theme.grid_color, None);
        assert_eq!(chart.theme.pane_gradient, None);
        assert!(chart.theme.show_grid && chart.theme.show_crosshair);
        assert!(chart.theme.show_price_axis && chart.theme.show_time_axis);
        assert!(chart.theme.show_price_line && chart.theme.candle_parts.body_up);
        assert!(chart.watermark.is_none());
        assert!(t.app.pane_countdown_ms(0).is_some());
        assert!(chart_has_text(t.app.pane_chart(0).unwrap(), "01:00"));
        assert_eq!(chart.timezone, "UTC");
        assert_eq!(t.app.settings().timezone, "UTC");
    };

    // ---- Cancel button reverts charts, settings and timezone -----------------------------
    edit_everything(&mut t);
    t.click_id(ids::chart_settings_cancel());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_dialog().is_none());
    assert_default_look(&mut t);
    assert!(t.app.pane_chart(0).unwrap().watermark.is_none());

    // Reopening shows the committed defaults again.
    t.click_id(ids::top_chart_settings());
    t.frame();
    assert_eq!(t.app.chart_settings_tab(), Some(ChartSettingsTab::Symbol));
    assert_eq!(
        t.ensure_node(ids::chart_color_button("body_up")).name,
        "#0D1117"
    );
    assert!(is_checked(&t, ids::chart_settings_body_up()));
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    assert_eq!(
        t.ensure_node(ids::chart_color_button("grid")).name,
        "#2C3B4C"
    );
    t.click_id(ids::chart_settings_cancel());
    t.frame();

    // ---- Esc reverts too -------------------------------------------------------------
    edit_everything(&mut t);
    t.key(Key::Escape);
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_dialog().is_none());
    assert_default_look(&mut t);

    // ---- Commit a non-default baseline: Reset defaults resets the preview, Cancel restores
    // the snapshot, OK commits the reset defaults --------------------------------------------
    edit_everything(&mut t);
    let baseline = t.app.effective_chart_settings().clone();
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert_eq!(*t.app.chart_settings(), baseline);
    assert_eq!(t.app.settings().timezone, "America/New_York");
    t.app.save_snapshot().expect("snapshot baseline");
    t.wait_saved();

    // Open again, change more, then Reset defaults: preview returns to defaults immediately,
    // the dialog stays open and the committed baseline is untouched until OK.
    t.click_id(ids::top_chart_settings());
    t.frame();
    set_color_via_picker(&mut t, ChartColorField::Crosshair, "#ABCDEF");
    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    t.set_text_input(ids::chart_settings_watermark_text(), "CHANGED");
    t.frame();
    assert_ne!(t.app.effective_chart_settings(), &baseline);
    t.click_id(ids::chart_settings_reset());
    t.frame();
    assert_eq!(
        t.app.dialog(),
        Some(Dialog::ChartSettings),
        "dialog stays open"
    );
    assert_eq!(
        *t.app.effective_chart_settings(),
        ChartSettings::default(),
        "Reset defaults previews defaults immediately"
    );
    assert_eq!(t.app.effective_timezone(), "UTC");
    assert_eq!(
        *t.app.chart_settings(),
        baseline,
        "committed baseline untouched"
    );
    assert_eq!(t.app.settings().timezone, "America/New_York");
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.theme.candle_body_up, Color::TRANSPARENT);
    assert_eq!(chart.theme.pane_gradient, None);
    assert_eq!(chart.theme.grid_color, None);
    assert_eq!(chart.theme.crosshair, ChartTheme::dark().crosshair);
    assert!(
        chart.theme.show_grid && chart.theme.show_price_axis && chart.theme.candle_parts.body_up
    );
    assert!(chart.watermark.is_none());
    assert!(t.app.pane_countdown_ms(0).is_some());
    assert_eq!(chart.timezone, "UTC");
    assert_eq!(t.app.chart_form_watermark_draft(), "OCHART");
    assert_eq!(
        t.ensure_node(ids::chart_settings_watermark_text())
            .value
            .as_deref(),
        Some("OCHART")
    );
    assert_eq!(
        t.ensure_node(ids::chart_color_button("grid")).name,
        "#2C3B4C"
    );
    // Cancel after Reset restores the baseline snapshot.
    t.click_id(ids::chart_settings_cancel());
    t.frame();
    assert_eq!(*t.app.chart_settings(), baseline);
    assert_eq!(t.app.settings().timezone, "America/New_York");
    t.frame();
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(
        chart.theme.pane_gradient,
        Some((Color::rgb(0x0D, 0x11, 0x17), Color::rgb(0x13, 0x19, 0x20)))
    );
    assert!(chart.watermark.is_some());
    assert!(!chart.theme.show_grid);
    assert_eq!(chart.timezone, "America/New_York");

    // Reset defaults then OK commits the defaults (and UTC), persists them and survives reload.
    t.click_id(ids::top_chart_settings());
    t.frame();
    set_color_via_picker(&mut t, ChartColorField::Grid, "#0A0B0C");
    t.click_id(ids::chart_settings_reset());
    t.frame();
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert_eq!(*t.app.chart_settings(), ChartSettings::default());
    assert_eq!(t.app.settings().timezone, "UTC");
    assert_eq!(t.app.effective_chart_settings(), &ChartSettings::default());
    t.app.save_snapshot().expect("snapshot reset");
    t.wait_saved();
    let prefs = fs::read_to_string(root.workspace_dir().join("app-prefs.conf")).expect("prefs");
    for line in [
        "chart.background_mode=solid",
        "chart.show_body_up=1",
        "chart.show_border_down=1",
        "chart.show_wick_up=1",
        "chart.show_grid=1",
        "chart.show_crosshair=1",
        "chart.show_countdown=1",
        "chart.show_status_ohlc=1",
        "chart.show_watermark=0",
        "chart.watermark_text=OCHART",
        "chart.grid=\n",
        "chart.background=\n",
        "chart.watermark=\n",
    ] {
        assert!(
            prefs.contains(line),
            "reset sidecar missing {line:?}:\n{prefs}"
        );
    }
    drop(t);
    let t2 = TestApp::launch(&root, 200);
    assert_eq!(*t2.app.chart_settings(), ChartSettings::default());
    assert_eq!(t2.app.settings().timezone, "UTC");

    // Reset defaults with nothing changed is a no-op: OK leaves committed defaults intact.
    let mut r = TestApp::launch(&TestRoot::new(), 200);
    r.click_id(ids::top_chart_settings());
    r.frame();
    r.click_id(ids::chart_settings_reset());
    r.click_id(ids::chart_settings_ok());
    r.frame();
    assert_eq!(*r.app.chart_settings(), ChartSettings::default());
    assert_eq!(r.app.settings().timezone, "UTC");
}

#[test]
fn chart_settings_persist_reload_ignore_corrupt_lines_and_new_visibility_keys() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    t.click_id(ids::top_chart_settings());
    t.frame();

    // Every colour field through the picker, every candle part switch, every toggle and the
    // timezone, all as preview edits until OK.
    let mut colors = Vec::new();
    for (index, field) in ChartColorField::ALL.iter().copied().enumerate() {
        let color = Color::rgb(
            0x10 + (index as u8) * 11,
            0x20 + (index as u8) * 7,
            0x30 + (index as u8) * 5,
        );
        colors.push((field, color));
        set_color_via_picker(&mut t, field, &format_hex_color(color));
    }
    select_chart_tab(&mut t, ChartSettingsTab::Symbol);
    for toggle in CandlePartToggle::ALL {
        let widget = match toggle {
            CandlePartToggle::BodyUp => ids::chart_settings_body_up(),
            CandlePartToggle::BodyDown => ids::chart_settings_body_down(),
            CandlePartToggle::BorderUp => ids::chart_settings_border_up(),
            CandlePartToggle::BorderDown => ids::chart_settings_border_down(),
            CandlePartToggle::WickUp => ids::chart_settings_wick_up(),
            CandlePartToggle::WickDown => ids::chart_settings_wick_down(),
        };
        assert!(is_checked(&t, widget));
        t.click_id(widget);
        t.frame();
        assert!(!is_checked(&t, widget), "{toggle:?} unchecked");
        assert!(!toggle.get(t.app.effective_chart_settings()));
    }
    // Re-enable body down and wick up so both 0 and 1 values round-trip.
    t.click_id(ids::chart_settings_body_down());
    t.click_id(ids::chart_settings_wick_up());
    t.frame();

    select_chart_tab(&mut t, ChartSettingsTab::Canvas);
    t.choose_dropdown(ids::chart_settings_bg_mode(), 1);
    t.click_id(ids::chart_settings_grid());
    t.click_id(ids::chart_settings_watermark_visible());
    t.set_text_input(ids::chart_settings_watermark_text(), "OCHART PRO");
    select_chart_tab(&mut t, ChartSettingsTab::ScalesAndLines);
    t.click_id(ids::chart_settings_crosshair());
    t.click_id(ids::chart_settings_price_scale());
    t.click_id(ids::chart_settings_time_scale());
    t.click_id(ids::chart_settings_price_line());
    t.click_id(ids::chart_settings_countdown());
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    t.click_id(ids::chart_settings_status_ohlc());
    let zones = ochart_core::civil::TimeZone::available();
    let ny = zones
        .iter()
        .position(|zone| *zone == "America/New_York")
        .expect("New York zone");
    t.choose_dropdown(ids::chart_settings_timezone(), ny);
    t.frame();
    assert_eq!(t.app.settings().timezone, "UTC");
    assert_eq!(t.app.settings().chart, ChartSettings::default());
    let expected = t.app.effective_chart_settings().clone();
    assert_eq!(expected.background_mode, BackgroundMode::Gradient);
    assert!(!expected.show_body_up && expected.show_body_down);
    assert!(!expected.show_border_up && !expected.show_border_down);
    assert!(expected.show_wick_up && !expected.show_wick_down);
    assert!(!expected.show_grid && !expected.show_crosshair);
    assert!(!expected.show_price_scale && !expected.show_time_scale);
    assert!(!expected.show_price_line && !expected.show_countdown);
    assert!(!expected.show_status_ohlc && expected.show_watermark);
    assert_eq!(expected.watermark_text, "OCHART PRO");
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(*t.app.chart_settings(), expected);
    assert_eq!(t.app.settings().timezone, "America/New_York");

    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    let prefs_path = root.workspace_dir().join("app-prefs.conf");
    let prefs_text = fs::read_to_string(&prefs_path).expect("prefs sidecar");
    let hex = |field: ChartColorField| format_hex_color(expected.color(field).unwrap());
    for line in [
        format!("chart.body_up={}", hex(ChartColorField::BodyUp)),
        format!("chart.body_down={}", hex(ChartColorField::BodyDown)),
        format!("chart.border_up={}", hex(ChartColorField::BorderUp)),
        format!("chart.border_down={}", hex(ChartColorField::BorderDown)),
        format!("chart.wick_up={}", hex(ChartColorField::WickUp)),
        format!("chart.wick_down={}", hex(ChartColorField::WickDown)),
        format!("chart.background={}", hex(ChartColorField::Background)),
        format!("chart.gradient_top={}", hex(ChartColorField::GradientTop)),
        format!(
            "chart.gradient_bottom={}",
            hex(ChartColorField::GradientBottom)
        ),
        format!("chart.grid={}", hex(ChartColorField::Grid)),
        format!("chart.crosshair={}", hex(ChartColorField::Crosshair)),
        format!("chart.axis_text={}", hex(ChartColorField::AxisText)),
        format!("chart.price_line={}", hex(ChartColorField::PriceLine)),
        format!("chart.watermark={}", hex(ChartColorField::Watermark)),
    ] {
        assert!(
            prefs_text.contains(&line),
            "missing {line:?} in sidecar:\n{prefs_text}"
        );
    }
    for line in [
        "chart.background_mode=gradient",
        "chart.show_body_up=0",
        "chart.show_body_down=1",
        "chart.show_border_up=0",
        "chart.show_border_down=0",
        "chart.show_wick_up=1",
        "chart.show_wick_down=0",
        "chart.show_grid=0",
        "chart.show_crosshair=0",
        "chart.show_price_scale=0",
        "chart.show_time_scale=0",
        "chart.show_price_line=0",
        "chart.show_countdown=0",
        "chart.show_status_ohlc=0",
        "chart.show_watermark=1",
        "chart.watermark_text=OCHART PRO",
    ] {
        assert!(
            prefs_text.contains(line),
            "missing {line:?} in sidecar:\n{prefs_text}"
        );
    }
    drop(t);

    // Reload: every chart setting, visibility switch and the timezone are restored and applied.
    let mut t2 = TestApp::launch(&root, 200);
    assert_eq!(*t2.app.chart_settings(), expected);
    assert_eq!(t2.app.settings().timezone, "America/New_York");
    t2.frame();
    let chart = t2.app.pane_chart(0).unwrap();
    assert_eq!(chart.theme.candle_body_up, expected.candle_body_up.unwrap());
    let parts = chart.theme.candle_parts;
    assert!(!parts.body_up && parts.body_down);
    assert!(!parts.border_up && !parts.border_down);
    assert!(parts.wick_up && !parts.wick_down);
    assert_eq!(
        chart.theme.pane_gradient,
        Some((
            expected.gradient_top.unwrap(),
            expected.gradient_bottom.unwrap()
        ))
    );
    assert!(!chart.theme.show_grid && !chart.theme.show_crosshair);
    assert!(!chart.theme.show_price_axis && !chart.theme.show_time_axis);
    assert_eq!(chart.theme.crosshair, expected.crosshair_color.unwrap());
    assert_eq!(
        chart.theme.axis_text_color(),
        expected.axis_text_color.unwrap()
    );
    assert_eq!(chart.theme.price_line_color, expected.price_line_color);
    assert!(!chart.theme.show_price_line);
    let mark = chart.watermark.as_ref().expect("watermark restored");
    assert_eq!(mark.text, "OCHART PRO");
    assert_eq!(mark.color, expected.watermark_color.unwrap());
    assert_eq!(chart.timezone, "America/New_York");
    assert_eq!(t2.app.pane_countdown_ms(0), None);
    let status_t2 = status_strip_text(&mut t2);
    assert!(
        !status_t2.contains(" H "),
        "status OHLC hidden after reload: {status_t2}"
    );
    drop(t2);

    // Corrupt / unknown sidecar lines are ignored without losing the valid ones.
    let corrupted = prefs_text
        .replace(
            &format!("chart.grid={}", hex(ChartColorField::Grid)),
            "chart.grid=bogus",
        )
        .replace("chart.show_body_up=0", "chart.show_body_up=maybe")
        .replace("chart.show_wick_down=0", "chart.show_wick_down=2")
        .replace(
            "chart.background_mode=gradient",
            "chart.background_mode=plasma",
        )
        + "chart.unknown_key=1\nchart.body_down=#12345\nchart.show_grid=notabool\n";
    fs::write(&prefs_path, corrupted).expect("write corrupt prefs");
    let mut t3 = TestApp::launch(&root, 200);
    t3.frame();
    assert_eq!(
        t3.app.chart_settings().candle_body_up,
        expected.candle_body_up
    );
    assert_eq!(
        t3.app.chart_settings().grid_color,
        None,
        "bogus grid ignored"
    );
    assert!(
        t3.app.chart_settings().show_body_up,
        "invalid show_body_up falls back to the default (true)"
    );
    assert!(
        t3.app.chart_settings().show_wick_down,
        "invalid show_wick_down falls back to the default (true)"
    );
    assert!(
        !t3.app.chart_settings().show_border_up,
        "valid switch lines still load"
    );
    assert_eq!(
        t3.app.chart_settings().background_mode,
        BackgroundMode::Solid,
        "unknown mode ignored"
    );
    assert_eq!(
        t3.app.chart_settings().candle_body_down,
        expected.candle_body_down,
        "appended invalid hex line for an already-valid key is ignored"
    );
    assert_eq!(t3.app.chart_settings().watermark_text, "OCHART PRO");
    assert_eq!(t3.app.settings().timezone, "America/New_York");
    // Workspace preferences still mirror the valid show_grid=0 from the sidecar.
    assert!(!t3.app.chart_settings().show_grid);
    let chart3 = t3.app.pane_chart(0).unwrap();
    assert_eq!(chart3.theme.pane_gradient, None);
    assert!(chart3.theme.candle_parts.body_up);
    assert!(!chart3.theme.candle_parts.border_up);
    drop(t3);

    // Without the sidecar, workspace preferences show_grid/show_crosshair still restore.
    fs::remove_file(&prefs_path).expect("remove sidecar");
    let t4 = TestApp::launch(&root, 200);
    assert!(!t4.app.chart_settings().show_grid);
    assert!(!t4.app.chart_settings().show_crosshair);
    assert_eq!(t4.app.chart_settings().candle_body_up, None);
    assert!(t4.app.chart_settings().show_body_up && t4.app.chart_settings().show_wick_down);
    assert_eq!(
        t4.app.chart_settings().background_mode,
        BackgroundMode::Solid
    );
    // Timezone is a workspace preference, so it still restores without the sidecar.
    assert_eq!(t4.app.settings().timezone, "America/New_York");
    drop(t4);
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
            Some(tf.duration_ms().expect("time timeframe")),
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

    // Toggles (Scales and lines tab): countdown off hides it; price line off hides the tag
    // and the countdown follows. Everything previews live and OK commits.
    t.click_id(ids::top_chart_settings());
    t.frame();
    select_chart_tab(&mut t, ChartSettingsTab::ScalesAndLines);
    t.click_id(ids::chart_settings_countdown());
    assert!(!t.app.effective_chart_settings().show_countdown);
    assert!(t.app.chart_settings().show_countdown);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    t.click_id(ids::chart_settings_countdown());
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("7d 00:00"));
    t.click_id(ids::chart_settings_price_line());
    assert!(!t.app.effective_chart_settings().show_price_line);
    t.frame();
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(tag_rects(t.app.pane_chart(0).unwrap()).is_empty());
    assert!(!chart_has_text(t.app.pane_chart(0).unwrap(), "7d 00:00"));
    t.click_id(ids::chart_settings_price_line());
    t.frame();
    assert_eq!(t.app.pane_countdown_text(0).as_deref(), Some("7d 00:00"));
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.chart_settings().show_countdown && t.app.chart_settings().show_price_line);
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

    // Dialog toggles (Scales and lines tab): previews live, OK commits.
    t.click_id(ids::top_chart_settings());
    t.frame();
    select_chart_tab(&mut t, ChartSettingsTab::ScalesAndLines);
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
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert_eq!(t.app.dialog(), None);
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
fn countdown_hidden_while_live_feed_is_reconnecting_and_returns_when_live() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let rows = history_rows(base, 4);
    let klines = binance_kline_history(&rows);
    let server = binance_dynamic_server(klines, 3_500);
    let forming_time = floor_minute(START_TIME_MS);
    // Five rejected handshakes keep the pane RECONNECTING (the feed keeps retrying past the
    // old five-attempt budget); the sixth connection streams a forming tick and heals it.
    let mut scripts: Vec<Vec<WsStep>> = (0..5).map(|_| vec![WsStep::RejectHandshake]).collect();
    scripts.push(vec![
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
    ]);
    let ws = MockWsServer::start(scripts);
    let provider = BinanceMockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options(1_000_000);
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let mut t = launch_live(&root, provider, options);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_for(&mut t, Duration::from_secs(15), |app| {
        matches!(
            app.app.pane_feed_state(0),
            Some(PaneFeedState::Reconnecting { .. })
        ) && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 4
            && app.app.source_clock_synced("BINANCE")
    });
    t.frame();
    assert_eq!(
        t.app.countdown_for_pane(0),
        None,
        "reconnecting hides the countdown"
    );
    assert_eq!(t.app.pane_countdown_ms(0), None);
    assert!(
        t.app.pane_source_now_ms(0).is_some(),
        "clock estimate still exists"
    );
    assert!(
        t.node(ids::pane_feed_retry(0)).is_none(),
        "reconnecting offers no Retry button (only OFFLINE/ERROR does)"
    );
    let chart = t.app.pane_chart(0).unwrap();
    assert!(
        !tag_rects(chart).is_empty(),
        "bars and last-price tag remain"
    );
    assert!(
        !chart_texts(chart)
            .iter()
            .any(|text| text.contains("00:52") || text.contains("00:55"))
    );

    // Without any user action the worker keeps retrying; LIVE heals the feed and the
    // countdown returns using the venue clock offset.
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

    // Toggle off / on through the Chart settings dialog (Status line tab): the preview hides
    // the readout behind the modal, OK commits it, and a second OK-confirmed toggle restores it.
    t.click_id(ids::top_chart_settings());
    t.frame();
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    t.click_id(ids::chart_settings_status_ohlc());
    assert!(!t.app.effective_chart_settings().show_status_ohlc);
    assert!(t.app.chart_settings().show_status_ohlc);
    t.click_id(ids::chart_settings_ok());
    t.frame();
    assert!(!t.app.chart_settings().show_status_ohlc);
    t.mouse_move(4.0, 4.0);
    t.frame();
    let status = status_strip_text(&mut t);
    assert!(
        !status.contains(" H ") && !status.contains(&expected_last),
        "{status}"
    );
    t.click_id(ids::top_chart_settings());
    t.frame();
    select_chart_tab(&mut t, ChartSettingsTab::StatusLine);
    t.click_id(ids::chart_settings_status_ohlc());
    t.click_id(ids::chart_settings_ok());
    t.frame();
    t.mouse_move(4.0, 4.0);
    t.frame();
    assert!(t.app.chart_settings().show_status_ohlc);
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
        t.click_id(ids::chart_settings_cancel());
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
        Some(ids::chart_settings_tabs()),
        "post-layout focus must stay on the non-input left tab list"
    );
    assert!(
        t.app.chart_dialog().is_some(),
        "dialog opened its preview state"
    );
    t.key(Key::Escape);
    assert_eq!(
        t.app.dialog(),
        None,
        "the first Escape must close Chart settings after opening via UIA"
    );
    assert!(t.app.chart_dialog().is_none());
}
