//! Live venue feed acceptance tests against local mock HTTP + WebSocket servers (Binance
//! adapter pointed at 127.0.0.1 via an injected adapter provider): history load, forming/closed
//! replacement once, reconnect healing, malformed message handling, cancellation on pane
//! change, per-pane error isolation, stale/delayed transitions with an injected clock, venue
//! metadata and the 1000-row watchlist virtualization budget.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::mocks::{MockHistoryServer, MockWsServer, RecordingNotifier, WsStep, binance_ws_kline};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::commands::CMD_ABOUT;
use ochart::ids;
use ochart::live_feed::{AdapterProvider, LiveFeedOptions};
use ochart::probe::BlockingProbe;
use ochart::state::{AppOptions, FeedState, LayoutMode, PaneFeedState, PaneLoadState};
use ochart_adapters::{BinanceAdapter, VenueAdapter};

const MINUTE: i64 = 60_000;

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

struct MockProvider {
    rest: String,
    ws: String,
}

impl AdapterProvider for MockProvider {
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

fn live_options() -> LiveFeedOptions {
    LiveFeedOptions {
        stale_after_ms: 60_000,
        delayed_after_ms: 1_000_000_000_000,
        backoff_base_ms: 20,
        backoff_max_ms: 100,
        max_attempts: 3,
        connect_timeout_ms: 2_000,
    }
}

fn launch_live(
    root: &TestRoot,
    bars: usize,
    adapter: MockProvider,
    options: LiveFeedOptions,
    probe: Option<Arc<BlockingProbe>>,
) -> TestApp {
    let notifier = RecordingNotifier::new();
    let mut app_options = AppOptions::headless(root.path())
        .with_demo_bars(bars)
        .with_adapter_provider(Arc::new(adapter))
        .with_live_feed_options(options)
        .with_notifier(Box::new(notifier));
    if let Some(probe) = probe {
        app_options = app_options.with_work_hook(probe);
    }
    let app = App::open(app_options).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn provider(history: &MockHistoryServer, ws: &MockWsServer) -> MockProvider {
    MockProvider {
        rest: history.base_url.clone(),
        ws: ws.url.clone(),
    }
}

fn wait_live_condition(
    t: &mut TestApp,
    timeout: Duration,
    mut predicate: impl FnMut(&TestApp) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        t.frame();
        if predicate(t) {
            return;
        }
        if Instant::now() > deadline {
            panic!(
                "live condition not met: feed={:?} load={:?} bars={} forming={:?} malformed={} error={:?}",
                t.app.pane_feed_state(0),
                t.app.pane_load_state(0),
                t.app.pane_bar_count(0),
                t.app.pane_forming(0).map(|bar| bar.close()),
                t.app.pane_feed_malformed(0),
                t.app.pane_feed_error(0),
            );
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn live_history_loads_then_forming_renders_and_closed_replaces_once() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 6 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 5));
    let t5 = base + 5 * MINUTE;
    let t6 = base + 6 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t5, 119.0, 121.0, 118.0, 120.0, 5.0, false,
        )),
        WsStep::Sleep(1000),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t5, 119.0, 122.0, 118.0, 121.5, 7.0, true,
        )),
        WsStep::Sleep(300),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t6, 121.5, 123.0, 121.0, 122.0, 6.0, false,
        )),
        WsStep::Sleep(300),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t6, 121.5, 125.0, 121.0, 124.5, 9.0, false,
        )),
        WsStep::Sleep(1500),
    ]]);
    let probe = Arc::new(BlockingProbe::new());
    let mut t = launch_live(
        &root,
        5,
        provider(&history, &ws),
        live_options(),
        Some(Arc::clone(&probe)),
    );
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Demo));

    // Pick BINANCE in the top-bar venue picker: history fetch + live socket start.
    t.choose_dropdown(ids::top_venue(), 1);
    let mut bar_counts = BTreeSet::new();
    let mut forming_closes = BTreeSet::new();
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        bar_counts.insert(app.app.pane_bar_count(0));
        if let Some(forming) = app.app.pane_forming(0) {
            forming_closes.insert((forming.close() * 10.0).round() as i64);
        }
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(124.5)
    });
    // Forming updates rendered without entering closed history; the closed message replaced the
    // forming bucket exactly once.
    assert!(
        forming_closes.contains(&1200),
        "forming close 120 was rendered: {forming_closes:?}"
    );
    assert!(
        bar_counts.contains(&5),
        "history loaded 5 bars first: {bar_counts:?}"
    );
    assert!(
        bar_counts.iter().all(|&count| count <= 6),
        "closed replaced forming once: {bar_counts:?}"
    );
    assert_eq!(t.app.pane_bar_count(0), 6);
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    assert_eq!(series.bars.len(), 6);
    assert!(
        series
            .bars
            .windows(2)
            .all(|pair| pair[0].time() < pair[1].time())
    );
    assert_eq!(series.bars[5].time(), t5);
    assert_eq!(
        series.bars[5].close(),
        121.5,
        "closed message finalized the forming bucket"
    );
    let forming = series.forming.expect("forming bar rendered on the chart");
    assert_eq!(forming.time(), t6);
    assert_eq!(forming.close(), 124.5);
    let text = t.semantics_text();
    assert!(
        text.contains("LIVE"),
        "pane header + status strip show LIVE: {text}"
    );
    assert!(text.contains("BINANCE"));
    // Probe + attribution: history work stayed on a worker thread.
    assert_eq!(probe.violations(), 0);
    assert!(probe.live_history_calls() >= 1);
    assert!(history.count() >= 1);
    assert!(ws.connection_count() >= 1);

    // Switching back to DEMO cancels the live socket/history and restores deterministic demo data.
    let connections_before = ws.connection_count();
    t.choose_dropdown(ids::top_venue(), 0);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Demo)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 5
            && app.app.pane_forming(0).is_none()
    });
    let history_requests = history.count();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        t.frame();
    }
    assert_eq!(
        t.app.pane_bar_count(0),
        5,
        "old live feed never writes after cancel"
    );
    assert_eq!(
        ws.connection_count(),
        connections_before,
        "cancelled socket did not reconnect"
    );
    assert_eq!(history.count(), history_requests);
    assert!(t.semantics_text().contains("DEMO:") || t.semantics_text().contains("DEMO BTCUSD"));
}

#[test]
fn live_reconnect_after_disconnect_heals_without_duplicates_or_gaps() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 3));
    let t3 = base + 3 * MINUTE;
    let t4 = base + 4 * MINUTE;
    let ws = MockWsServer::start(vec![
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t3, 124.0, 126.0, 123.0, 125.0, 2.0, false,
            )),
            WsStep::Sleep(120),
            WsStep::CloseAbrupt,
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t3, 124.0, 127.0, 123.0, 126.0, 3.0, false,
            )),
            WsStep::Sleep(120),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t3, 124.0, 127.5, 123.0, 127.0, 4.0, true,
            )),
            WsStep::Sleep(120),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t4, 127.0, 128.0, 126.5, 128.0, 2.0, false,
            )),
            WsStep::Sleep(160),
            WsStep::CloseFrame,
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t4, 127.0, 130.0, 126.5, 129.0, 5.0, false,
            )),
            WsStep::Sleep(800),
        ],
    ]);
    let mut options = live_options();
    options.max_attempts = 4;
    options.backoff_base_ms = 400;
    options.backoff_max_ms = 600;
    let mut t = launch_live(&root, 3, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(129.0)
            && app.app.pane_bar_count(0) == 4
            && ws.connection_count() >= 3
    });
    // State transitions are recorded by the app itself, so the assertion does not depend on
    // catching a short-lived state between two rendered frames.
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(
        labels.contains(&"RECONNECTING"),
        "reconnecting state was recorded: {labels:?}"
    );
    assert!(labels.contains(&"LIVE"), "{labels:?}");
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert_eq!(times, vec![base, base + MINUTE, base + 2 * MINUTE, t3]);
    assert_eq!(series.bars[3].close(), 127.0);
    let forming = series.forming.expect("latest forming after heal");
    assert_eq!(forming.time(), t4);
    assert_eq!(forming.close(), 129.0);
}

#[test]
fn malformed_ws_message_is_ignored_and_logged_without_crashing() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(String::from("{this is not valid json")),
        WsStep::Sleep(250),
        WsStep::Text(String::from(
            "{\"e\":\"kline\",\"s\":\"BTCUSDT\",\"k\":{\"i\":\"1m\",\"t\":\"bad\"}}",
        )),
        WsStep::Sleep(250),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 139.0, 141.0, 138.0, 140.0, 3.0, false,
        )),
        WsStep::Sleep(800),
    ]]);
    let mut options = live_options();
    options.stale_after_ms = 60_000;
    let mut t = launch_live(&root, 2, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(140.0)
            && app.app.pane_feed_malformed(0) >= 2
    });
    assert_eq!(t.app.pane_feed_malformed(0), 2);
    assert!(
        t.app.pane_feed_error(0).is_some(),
        "malformed message detail is recorded"
    );
    assert_eq!(
        t.app.pane_bar_count(0),
        2,
        "bad messages never create or alter bars"
    );
    assert!(t.app.pane_forming(0).is_some());
    // The connection stayed alive after the malformed messages.
    assert_eq!(ws.connection_count(), 1);
}

#[test]
fn changing_source_cancels_old_feed_and_ignores_late_messages() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 3));
    let t3 = base + 3 * MINUTE;
    let t4 = base + 4 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t3, 199.0, 201.0, 198.0, 200.0, 2.0, false,
        )),
        WsStep::Sleep(1200),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t3, 199.0, 203.0, 198.0, 202.0, 4.0, true,
        )),
        WsStep::Sleep(800),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t4, 202.0, 204.0, 201.0, 203.0, 2.0, false,
        )),
        WsStep::Sleep(600),
    ]]);
    let mut t = launch_live(&root, 3, provider(&history, &ws), live_options(), None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(200.0)
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });
    let connections_before = ws.connection_count();
    // Change the source before the closed message lands: the old feed must be cancelled.
    t.choose_dropdown(ids::top_venue(), 0);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Demo)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 3
    });
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(10));
        t.frame();
    }
    assert_eq!(
        t.app.pane_bar_count(0),
        3,
        "late messages from the cancelled feed are ignored"
    );
    assert_eq!(t.app.pane_forming(0), None);
    assert_eq!(ws.connection_count(), connections_before);
    let history_requests = history.count();
    // Selecting the live venue again starts a fresh connection + history fetch.
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 3
    });
    assert!(ws.connection_count() > connections_before);
    assert!(history.count() > history_requests);
}

#[test]
fn one_failing_venue_does_not_break_another_pane() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 149.0, 151.0, 148.0, 150.0, 2.0, false,
        )),
        WsStep::Sleep(500),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 149.0, 152.0, 148.0, 151.0, 3.0, false,
        )),
        WsStep::Sleep(4000),
    ]]);
    let probe = Arc::new(BlockingProbe::new());
    let mut t = launch_live(
        &root,
        2,
        provider(&history, &ws),
        live_options(),
        Some(Arc::clone(&probe)),
    );
    t.app.set_layout_mode(LayoutMode::TwoVertical);
    t.wait_ready();
    t.app.set_active_pane(0);
    t.frame();
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(150.0)
    });
    // Pane 1 picks OKX, whose adapter is not provided: explicit per-pane error only.
    t.app.set_active_pane(1);
    t.frame();
    t.choose_dropdown(ids::top_venue(), 3);
    t.frame();
    t.frame();
    assert!(matches!(
        t.app.pane_load_state(1),
        Some(PaneLoadState::Error(_))
    ));
    assert_eq!(
        t.app.pane_feed_state(1),
        Some(&PaneFeedState::Error(String::from(
            "Venue OKX adapter is not available."
        )))
    );
    assert_eq!(
        t.app.feed_state(),
        FeedState::Offline,
        "status strip for active failed pane"
    );
    assert!(t.semantics_text().contains("ERROR"));
    // Pane 0 keeps streaming: the later forming update still arrives.
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(151.0)
    });
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Live));
    assert!(matches!(
        t.app.pane_load_state(1),
        Some(PaneLoadState::Error(_))
    ));
    // Switching back to pane 0 shows its live state in the status strip.
    t.app.set_active_pane(0);
    t.frame();
    assert_eq!(t.app.feed_state(), FeedState::Live);
    assert!(t.semantics_text().contains("LIVE"));
    assert_eq!(probe.violations(), 0);
}

#[test]
fn stale_and_delayed_states_follow_the_injected_clock() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 149.0, 151.0, 148.0, 150.0, 2.0, false,
        )),
        WsStep::Sleep(2000),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 149.0, 152.0, 148.0, 151.0, 3.0, false,
        )),
        WsStep::Sleep(2000),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 149.0, 153.0, 148.0, 152.0, 4.0, false,
        )),
        WsStep::Sleep(1200),
    ]]);
    let mut options = live_options();
    options.stale_after_ms = 200;
    options.delayed_after_ms = 5_000;
    let mut t = launch_live(&root, 2, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(150.0)
    });
    // No data for longer than stale_after_ms (injected clock) -> STALE in header + status strip.
    t.advance_ms(300);
    t.frame();
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Stale));
    assert_eq!(t.app.feed_state(), FeedState::Stale);
    let count = t.semantics_text().matches("STALE").count();
    assert!(
        count >= 2,
        "STALE shown in status strip and pane header, found {count}"
    );
    // The next live message heals the stale state.
    wait_live_condition(&mut t, Duration::from_secs(5), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(151.0)
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });
    // Moving the injected clock well past the bar bucket marks the stream DELAYED.
    t.advance_ms(120_000);
    t.frame();
    wait_live_condition(&mut t, Duration::from_secs(5), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(152.0)
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Delayed)
    });
    assert_eq!(t.app.feed_state(), FeedState::Delayed);
    let text = t.semantics_text();
    assert!(text.matches("DELAYED").count() >= 2, "{text}");
}

#[test]
fn venue_catalog_metadata_shown_in_about_and_symbol_picker_switches_live_symbol() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 159.0, 161.0, 158.0, 160.0, 2.0, false,
        )),
        WsStep::Sleep(5000),
    ]]);
    let mut t = launch_live(&root, 2, provider(&history, &ws), live_options(), None);
    let catalog = t.app.venue_catalog().to_vec();
    assert_eq!(catalog.len(), 7);
    let codes: Vec<&str> = catalog.iter().map(|info| info.code.as_str()).collect();
    assert_eq!(
        codes,
        vec![
            "BINANCE",
            "BYBIT",
            "OKX",
            "COINBASE",
            "KRAKEN",
            "HYPERLIQUID",
            "DERIBIT"
        ]
    );
    assert!(
        catalog
            .iter()
            .all(|info| info.supports_history && info.supports_live)
    );
    assert!(
        catalog
            .iter()
            .all(|info| !info.attribution.is_empty() && !info.rate_limit.is_empty())
    );
    // About dialog surfaces attribution, terms snapshot, rate limits and docs URLs.
    t.app.run_command(CMD_ABOUT);
    t.frame();
    let text = t.semantics_text();
    for info in &catalog {
        assert!(
            text.contains(&info.attribution),
            "attribution missing for {}",
            info.code
        );
        assert!(
            text.contains(&info.rate_limit),
            "rate limit metadata missing for {}",
            info.code
        );
        assert!(text.contains(&info.terms_snapshot));
        assert!(text.contains(&info.terms_class));
    }
    assert!(text.contains("Keyless public market data"));
    t.click_id(ids::about_close());
    t.frame();

    // Picker switches the active pane to BINANCE with its canonical default symbol.
    t.choose_dropdown(ids::top_venue(), 1);
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_bar_count(0) == 2
    });
    let requests_before = history.count();
    // Symbol search over the venue's canonical symbols switches to ETHUSDT.
    t.set_text_input(ids::top_search(), "ETH");
    t.frame();
    t.choose_dropdown(ids::top_symbol(), 0);
    t.frame();
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSDT"));
    assert_eq!(t.app.search_text(), "");
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_bar_count(0) == 2
            && history.count() > requests_before
    });
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
}

#[test]
fn watchlist_with_1000_rows_virtualizes_realized_items_within_budget() {
    let root = TestRoot::new();
    {
        let (mut store, _report) =
            ochart_storage::WorkspaceStore::open(root.workspace_dir()).expect("open store");
        let mut doc = store.document().clone();
        doc.watchlists = vec![ochart_storage::Watchlist {
            id: String::from("default"),
            name: String::from("Watchlist"),
            entries: (0..1000)
                .map(|index| ochart_storage::SeriesRef {
                    symbol: format!("SYM{index:04}"),
                    venue: Some(String::from("DEMO")),
                    timeframe: String::from("1m"),
                    dataset_id: None,
                })
                .collect(),
        }];
        store.save_document(&doc).expect("seed watchlist");
    }
    let notifier = RecordingNotifier::new();
    let app = App::open(
        AppOptions::headless(root.path())
            .with_demo_bars(8)
            .with_notifier(Box::new(notifier)),
    )
    .expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    assert_eq!(t.app.watchlist().len(), 1000);
    let list = t.node(ids::wl_list()).expect("watchlist semantics node");
    let mut rows = 0usize;
    for child in &list.children {
        if child.role == ochart_ui::Role::ListItem {
            rows += 1;
        }
    }
    assert!(rows > 0, "visible watchlist rows are realized");
    assert!(
        rows < 60,
        "1000-row watchlist realizes only visible rows, found {rows}"
    );
    // Frame budget: 10 full frames with the 1000-row watchlist stay well under budget.
    let started = Instant::now();
    for _ in 0..10 {
        t.frame();
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "10 frames with a 1000-row watchlist took {elapsed:?}"
    );
}

#[test]
fn offline_after_reconnect_exhaustion_exposes_retry_and_heals() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let t3 = base + 3 * MINUTE;
    // Outage: the first three sockets close immediately (initial connect + 2 retries).
    // Once the reconnect budget is exhausted the pane goes OFFLINE; every later socket
    // (after pressing Retry) runs the healthy fallback script.
    let ws = MockWsServer::start_with_fallback(
        vec![
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t2, 149.0, 151.0, 148.0, 150.0, 2.0, false,
            )),
            WsStep::Sleep(100),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t2, 149.0, 152.0, 148.0, 151.0, 3.0, true,
            )),
            WsStep::Sleep(60),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t3, 151.0, 153.0, 150.5, 152.0, 2.0, false,
            )),
            WsStep::Sleep(800),
        ],
    );
    let mut options = live_options();
    options.max_attempts = 2;
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let mut t = launch_live(&root, 2, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        matches!(app.app.pane_feed_state(0), Some(PaneFeedState::Offline(_)))
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 2
            && ws.connection_count() >= 3
    });
    let offline_detail = match t.app.pane_feed_state(0) {
        Some(PaneFeedState::Offline(detail)) => detail.clone(),
        other => panic!("expected Offline, got {other:?}"),
    };
    assert!(!offline_detail.is_empty());
    assert_eq!(
        ws.connection_count(),
        3,
        "initial connection + 2 reconnect attempts"
    );
    assert!(
        t.app
            .pane_feed_transitions(0)
            .iter()
            .any(|state| matches!(state, PaneFeedState::Reconnecting { .. })),
        "reconnect attempts were recorded: {:?}",
        t.app.pane_feed_transitions(0)
    );
    // The OFFLINE pane keeps cached bars, shows the chip and exposes a header Retry button.
    assert_eq!(t.app.feed_state(), FeedState::Offline);
    let text = t.semantics_text();
    assert!(text.contains("OFFLINE"), "{text}");
    let retry = t.ensure_node(ids::pane_feed_retry(0));
    assert_eq!(retry.name, "Retry");
    assert!(retry.bounds.w > 0.0 && retry.bounds.h > 0.0);
    let history_requests = history.count();
    assert!(history_requests >= 1);

    // Retry restarts history + WebSocket for the pane and heals with no duplicate bars.
    t.click_id(ids::pane_feed_retry(0));
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(152.0)
            && app.app.pane_bar_count(0) == 3
    });
    assert!(
        history.count() > history_requests,
        "retry fetched history again"
    );
    assert_eq!(
        ws.connection_count(),
        4,
        "retry opened exactly one new socket"
    );
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    let offline_pos = labels
        .iter()
        .rposition(|label| *label == "OFFLINE")
        .expect("offline recorded");
    let after_retry = &labels[offline_pos + 1..];
    assert!(
        after_retry.contains(&"LIVE"),
        "retry reached LIVE: {after_retry:?}"
    );
    assert!(
        after_retry
            .iter()
            .any(|label| *label == "CONNECTING" || *label == "RECONNECTING"),
        "retry passed through CONNECTING/RECONNECTING: {after_retry:?}"
    );
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert_eq!(times, vec![base, base + MINUTE, t2]);
    assert_eq!(series.bars[2].close(), 151.0);
    let forming = series.forming.expect("healed forming bar");
    assert_eq!(forming.time(), t3);
    assert_eq!(forming.close(), 152.0);
    // Retry is only offered while the feed is failed.
    assert!(t.node(ids::pane_feed_retry(0)).is_none());
    assert!(
        !t.app.retry_pane_feed(0),
        "healthy feed does not need a retry"
    );
}

#[test]
fn reselecting_same_venue_after_offline_retries_the_feed() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    let ws = MockWsServer::start_with_fallback(
        vec![
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
            vec![WsStep::RejectHandshake],
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t2, 139.0, 141.0, 138.0, 140.0, 2.0, false,
            )),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t2, 139.0, 142.0, 138.0, 141.0, 3.0, true,
            )),
            WsStep::Sleep(800),
        ],
    );
    let mut options = live_options();
    options.max_attempts = 2;
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let mut t = launch_live(&root, 2, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        matches!(app.app.pane_feed_state(0), Some(PaneFeedState::Offline(_)))
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && ws.connection_count() >= 3
    });
    let history_requests = history.count();
    // Selecting the same live venue again retries instead of doing nothing.
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_bar_count(0) == 3
            && app.app.pane_chart(0).is_some_and(|chart| {
                chart.panes[0]
                    .series
                    .bars
                    .last()
                    .is_some_and(|bar| bar.close() == 141.0)
            })
    });
    assert!(history.count() > history_requests);
    assert_eq!(ws.connection_count(), 4);
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    let offline_pos = labels
        .iter()
        .rposition(|label| *label == "OFFLINE")
        .expect("offline recorded");
    assert!(labels[offline_pos + 1..].contains(&"LIVE"));
}
