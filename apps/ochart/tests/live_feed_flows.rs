//! Live venue feed acceptance tests against local mock HTTP + WebSocket servers (Binance
//! adapter pointed at 127.0.0.1 via an injected adapter provider): history load, forming/closed
//! replacement once, reconnect healing, malformed message handling, cancellation on pane
//! change, per-pane error isolation, stale/delayed transitions with an injected clock, venue
//! metadata and the 1000-row watchlist virtualization budget.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::mocks::{
    MockHistoryServer, MockWsServer, RangeHistoryServer, RecordingNotifier, WsStep,
    binance_ws_kline, query_number,
};
use common::{START_TIME_MS, TestApp, TestRoot, no_live_venues};
use ochart::app::App;
use ochart::commands::{CMD_ABOUT, study_add_command};
use ochart::ids;
use ochart::live_feed::{
    AdapterProvider, LIVE_INITIAL_HISTORY_BARS, LIVE_OLDER_HISTORY_BARS, LiveFeedOptions,
};
use ochart::probe::BlockingProbe;
use ochart::state::{AppOptions, FeedState, LayoutMode, PaneFeedState, PaneLoadState};
use ochart::studies::StudyStatus;
use ochart_adapters::{BinanceAdapter, CoinbaseAdapter, LiveSubscription, VenueAdapter};
use ochart_core::{BarUpdate, SeriesKey, Time, Timeframe};
use ochart_net::{CancelToken, HttpClient, HttpRequest};
use ochart_sdk::AdapterError;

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
        connect_timeout_ms: 2_000,
        keepalive_override_ms: None,
    }
}

fn launch_live<P: AdapterProvider + 'static>(
    root: &TestRoot,
    bars: usize,
    adapter: P,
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

/// History-only request targets recorded by the Binance-shaped range server.
///
/// Venue selection also triggers a background symbol-catalog request to /api/v3/exchangeInfo
/// on the same mock base URL; these helpers keep the exact history-pagination assertions
/// scoped to kline requests.
fn kline_requests(server: &RangeHistoryServer) -> Vec<String> {
    server
        .requests
        .lock()
        .expect("requests")
        .iter()
        .filter(|target| target.starts_with("/api/v3/klines"))
        .cloned()
        .collect()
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
    let app = App::open(no_live_venues(
        AppOptions::headless(root.path())
            .with_demo_bars(8)
            .with_notifier(Box::new(notifier)),
    ))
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
fn auto_reconnect_beyond_old_limit_retries_gap_refetch_and_heals() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let t1 = base + MINUTE;
    let t2 = base + 2 * MINUTE;
    let t3 = base + 3 * MINUTE;
    let t4 = base + 4 * MINUTE;
    // Connection 1 connects and drops; connections 2-8 (seven consecutive attempts) are
    // rejected during the outage - more than the old five-attempt reconnect budget. The ninth
    // connection succeeds and streams a fresh forming tick.
    let mut scripts: Vec<Vec<WsStep>> = vec![vec![WsStep::Sleep(30), WsStep::CloseAbrupt]];
    scripts.extend((0..7).map(|_| vec![WsStep::RejectHandshake]));
    scripts.push(vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t4, 152.0, 154.0, 151.5, 153.0, 2.0, false,
        )),
        WsStep::Sleep(5_000),
    ]);
    let ws = MockWsServer::start(scripts);
    let server = RangeHistoryServer::start(history_rows(base, 2), 0);
    let mut options = live_options();
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let adapter = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t = launch_live(&root, 2, adapter, options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 2
            && ws.connection_count() >= 1
            && app
                .app
                .pane_feed_transitions(0)
                .iter()
                .any(|state| matches!(state, PaneFeedState::Reconnecting { .. }))
    });
    // While the socket is down two bars close (t2, t3) and the REST history endpoint is also
    // failing, so the reconnect gap refetch must retry until the venue recovers.
    {
        let mut rows = server.rows.lock().expect("rows");
        rows.push((t2, 150.0, 151.0, 149.0, 150.5, 10.0));
        rows.push((t3, 150.5, 152.0, 150.0, 151.5, 10.0));
    }
    server.fail_all.store(true, Ordering::SeqCst);
    // The worker keeps reconnecting past the old limit: the ninth connection opens, reports
    // LIVE and streams the forming bar even while the REST gap refetch is failing.
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(153.0)
            && ws.connection_count() >= 9
    });
    // The gap refetch failed at least once (initial history + at least two failed gap
    // attempts) and reported the retrying detail while the socket stayed LIVE.
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app
            .pane_feed_error(0)
            .is_some_and(|error| error.contains("history refetch after reconnect failed"))
            && kline_requests(&server).len() >= 3
    });
    assert_eq!(
        t.app.pane_feed_state(0),
        Some(&PaneFeedState::Live),
        "gap refetch failures never drop the live socket"
    );
    assert_eq!(
        t.app.pane_bar_count(0),
        2,
        "missed bars stay unhealed while the REST endpoint fails"
    );
    // Venue REST recovers: the retrying gap worker succeeds, backfills t2/t3 without
    // duplicates, clears the error detail and refreshes the persistent history cache.
    server.fail_all.store(false, Ordering::SeqCst);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_bar_count(0) == 4
            && app.app.pane_feed_error(0).is_none()
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert_eq!(times, vec![base, t1, t2, t3]);
    let forming = series.forming.expect("healed forming bar");
    assert_eq!(forming.time(), t4);
    assert_eq!(forming.close(), 153.0);
    let cache_dir = ochart::history_cache::cache_dir(&root.workspace_dir());
    let cached_rows = || -> usize {
        let mut rows = 0usize;
        if let Ok(entries) = std::fs::read_dir(&cache_dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().ends_with(".cache")
                    && let Ok(text) = std::fs::read_to_string(entry.path())
                    && let Some(header) = text.lines().next()
                {
                    rows = rows.max(
                        header
                            .split('\t')
                            .nth(6)
                            .and_then(|value| value.parse::<usize>().ok())
                            .unwrap_or(0),
                    );
                }
            }
        }
        rows
    };
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        t.frame();
        if cached_rows() >= 4 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "gap heal never refreshed the persistent cache (rows={})",
            cached_rows()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // The outage healed automatically: no Retry action was needed or offered, and the transient
    // network failure never became OFFLINE.
    assert!(t.node(ids::pane_feed_retry(0)).is_none());
    assert!(
        !t.app.retry_pane_feed(0),
        "healthy feed does not need a retry"
    );
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(labels.contains(&"RECONNECTING"), "{labels:?}");
    assert!(labels.contains(&"LIVE"), "{labels:?}");
    assert!(
        !labels.contains(&"OFFLINE"),
        "transient socket failures never report OFFLINE: {labels:?}"
    );
    assert!(
        labels
            .iter()
            .filter(|label| **label == "RECONNECTING")
            .count()
            >= 2,
        "multiple reconnect states were recorded: {labels:?}"
    );
}

#[test]
fn reconnecting_outage_never_reports_offline_or_retry_and_heals_on_its_own() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 2));
    let t2 = base + 2 * MINUTE;
    // Six rejected handshakes in a row (old budget was five attempts), then a healthy stream.
    let mut scripts: Vec<Vec<WsStep>> = (0..6).map(|_| vec![WsStep::RejectHandshake]).collect();
    scripts.push(vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 139.0, 141.0, 138.0, 140.0, 2.0, false,
        )),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 139.0, 142.0, 138.0, 141.0, 3.0, false,
        )),
        WsStep::Sleep(5_000),
    ]);
    let ws = MockWsServer::start(scripts);
    let mut options = live_options();
    options.backoff_base_ms = 40;
    options.backoff_max_ms = 80;
    let mut t = launch_live(&root, 2, provider(&history, &ws), options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 2
            && app.app.pane_feed_state(0).is_some_and(|state| {
                matches!(
                    state,
                    PaneFeedState::Connecting | PaneFeedState::Reconnecting { .. }
                )
            })
            && ws.connection_count() >= 3
    });
    // While the handshakes are still being rejected the pane is CONNECTING/RECONNECTING with
    // no Retry button; it never reports OFFLINE and never stops retrying.
    t.frame();
    assert!(
        t.node(ids::pane_feed_retry(0)).is_none(),
        "Retry is only offered for OFFLINE/ERROR, not while reconnecting"
    );
    let text = t.semantics_text();
    assert!(!text.contains("OFFLINE"), "{text}");
    // Without any user action the worker keeps retrying and heals the pane.
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(141.0)
            && app.app.pane_bar_count(0) == 2
            && ws.connection_count() == 7
    });
    assert!(!t.app.retry_pane_feed(0));
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(labels.contains(&"RECONNECTING"), "{labels:?}");
    assert!(labels.contains(&"LIVE"), "{labels:?}");
    assert!(!labels.contains(&"OFFLINE"), "{labels:?}");
}

#[test]
fn reselecting_same_venue_after_history_failure_retries_the_feed() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 2 * MINUTE;
    let t2 = base + 2 * MINUTE;
    // The first history fetch fails (HTTP 500 for every request): no cached bars exist, so the
    // pane reports OFFLINE/ERROR with a Retry affordance. Transient socket failures never reach
    // this state (they stay RECONNECTING), but a history failure still requires an explicit
    // retry - selecting the same venue again on the recovered server must retry the feed.
    let server = RangeHistoryServer::start(history_rows(base, 2), 0);
    server.fail_all.store(true, Ordering::SeqCst);
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 139.0, 141.0, 138.0, 140.0, 2.0, false,
        )),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t2, 139.0, 142.0, 138.0, 141.0, 3.0, false,
        )),
        WsStep::Sleep(5_000),
    ]]);
    let adapter = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t = launch_live(&root, 2, adapter, live_options(), None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        matches!(app.app.pane_feed_state(0), Some(PaneFeedState::Offline(_)))
            && matches!(app.app.pane_load_state(0), Some(PaneLoadState::Error(_)))
            && app.app.pane_feed_error(0).is_some()
            && app.app.pane_bar_count(0) == 0
    });
    assert_eq!(t.app.feed_state(), FeedState::Offline);
    assert!(matches!(
        t.app.pane_feed_state(0),
        Some(PaneFeedState::Offline(_))
    ));
    assert!(t.app.pane_feed_error(0).is_some());
    // Venue recovers; selecting the same live venue again retries instead of doing nothing.
    server.fail_all.store(false, Ordering::SeqCst);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(15), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 2
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(141.0)
    });
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert!(t.app.pane_feed_error(0).is_none());
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(labels.contains(&"LIVE"), "{labels:?}");
    assert!(!t.app.retry_pane_feed(0), "healthy feed needs no retry");
}

/// Binance adapter wrapper that advertises venue keepalive text and a keepalive interval.
struct KeepaliveBinance {
    inner: BinanceAdapter,
    message: &'static str,
}

impl VenueAdapter for KeepaliveBinance {
    fn descriptor(&self) -> &ochart_adapters::VenueDescriptor {
        self.inner.descriptor()
    }

    fn default_symbols(&self) -> Vec<ochart_adapters::CanonicalSymbol> {
        self.inner.default_symbols()
    }

    fn canonical_symbol(&self, input: &str) -> Option<ochart_adapters::CanonicalSymbol> {
        self.inner.canonical_symbol(input)
    }

    fn max_history_bars(&self, timeframe: Timeframe) -> usize {
        self.inner.max_history_bars(timeframe)
    }

    fn history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError> {
        self.inner.history_request(series, limit, end_time)
    }

    fn parse_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        self.inner.parse_history(series, body)
    }

    fn live_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        let mut subscription = self.inner.live_subscription(series)?;
        subscription.keepalive_interval_ms = Some(30_000);
        Ok(subscription)
    }

    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        self.inner.handle_ws_message(series, message)
    }

    fn keepalive_message(&self) -> Option<&'static str> {
        Some(self.message)
    }

    fn throttle_history_request(&self, cancel: &CancelToken) -> Result<(), AdapterError> {
        self.inner.throttle_history_request(cancel)
    }

    fn fetch_history(
        &self,
        client: &HttpClient,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
        cancel: &CancelToken,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        self.inner
            .fetch_history(client, series, limit, end_time, cancel)
    }
}

struct KeepaliveProvider {
    rest: String,
    ws: String,
    message: &'static str,
}

impl AdapterProvider for KeepaliveProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        if venue.eq_ignore_ascii_case("BINANCE") {
            let inner = BinanceAdapter::with_endpoints(&self.rest, &self.ws).ok()?;
            Some(Arc::new(KeepaliveBinance {
                inner,
                message: self.message,
            }))
        } else {
            None
        }
    }
}

/// Drags the chart pane content right by `dx` pixels (positive = toward older bars) in one frame.
fn drag_chart_by(t: &mut TestApp, dx: f32) {
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let x0 = rect.x + rect.w * 0.25;
    let y0 = rect.y + rect.h * 0.5;
    t.mouse_down(x0, y0);
    t.mouse_move(x0 + dx, y0);
    t.mouse_up(x0 + dx, y0);
    t.frame();
}

#[test]
fn live_socket_sends_venue_keepalive_text_while_idle() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let history = MockHistoryServer::start(&history_rows(base, 3));
    let t3 = base + 3 * MINUTE;
    let keepalive_ms = 400u64;
    let ws = MockWsServer::start(vec![vec![
        // Keepalive #1 arrives ~interval after subscribing while the socket is idle.
        WsStep::ReadClientText { timeout_ms: 3000 },
        // Venue traffic arrives 0.6 x interval after keepalive #1 (off the keepalive phase). If
        // the traffic resets the idle timer, the next keepalive is due a full interval later.
        WsStep::Sleep(240),
        WsStep::Mark(String::from("traffic")),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", t3, 130.0, 131.0, 129.0, 130.5, 2.0, false,
        )),
        WsStep::ReadClientText { timeout_ms: 3000 },
        WsStep::ReadClientText { timeout_ms: 3000 },
        WsStep::Sleep(600),
    ]]);
    let provider = KeepaliveProvider {
        rest: history.base_url.clone(),
        ws: ws.url.clone(),
        message: "{\"op\":\"ping\"}",
    };
    let mut options = live_options();
    options.stale_after_ms = 600_000;
    options.keepalive_override_ms = Some(keepalive_ms);
    let mut t = launch_live(&root, 3, provider, options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live) && app.app.pane_bar_count(0) == 3
    });
    // Idle socket: the worker sends the adapter's keepalive text every overridden interval.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        t.frame();
        let texts = ws.client_texts.lock().expect("lock").clone();
        if texts.len() >= 3 {
            assert!(
                texts.iter().all(|text| text == "{\"op\":\"ping\"}"),
                "only the adapter keepalive text is sent: {texts:?}"
            );
            break;
        }
        if Instant::now() > deadline {
            panic!("mock WS server did not receive keepalive text frames: {texts:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let times = ws.client_text_times.lock().expect("lock").clone();
    let marks = ws.marks.lock().expect("lock").clone();
    assert!(
        times.len() >= 3,
        "three keepalive frames recorded: {times:?}"
    );
    let interval_ms = keepalive_ms as f64;
    for pair in times.windows(2) {
        let gap_ms = pair[1].duration_since(pair[0]).as_secs_f64() * 1000.0;
        assert!(
            gap_ms >= interval_ms * 0.8 && gap_ms <= interval_ms * 2.5,
            "keepalive frames are spaced about one interval apart: {gap_ms:.1} ms (interval {interval_ms} ms)"
        );
    }
    // Traffic 0.6 x interval after keepalive #1 must reset the idle timer: the next keepalive
    // arrives ~one full interval after the traffic, not ~0.4 x interval later on a fixed grid.
    let traffic_at = marks
        .iter()
        .find(|(label, _)| label == "traffic")
        .expect("traffic mark recorded")
        .1;
    let after_traffic_ms = times
        .iter()
        .find(|instant| **instant > traffic_at)
        .expect("keepalive after traffic")
        .duration_since(traffic_at)
        .as_secs_f64()
        * 1000.0;
    assert!(
        after_traffic_ms >= interval_ms * 0.85,
        "traffic resets the idle keepalive timer: next keepalive {after_traffic_ms:.1} ms after traffic (interval {interval_ms} ms; a fixed grid would fire ~{:.0} ms after traffic)",
        interval_ms * 0.4
    );
    assert!(
        after_traffic_ms <= interval_ms * 2.5,
        "keepalive after traffic stays near the interval: {after_traffic_ms:.1} ms"
    );
    // The data frame still arrives and is applied after keepalive traffic.
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_forming(0).map(|bar| bar.close()) == Some(130.5)
    });
    assert_eq!(probe_keepalive_state(&t), (PaneFeedState::Live, 3, true));
}

fn probe_keepalive_state(t: &TestApp) -> (PaneFeedState, usize, bool) {
    (
        t.app
            .pane_feed_state(0)
            .cloned()
            .unwrap_or(PaneFeedState::Demo),
        t.app.pane_bar_count(0),
        t.app.pane_forming(0).is_some(),
    )
}

#[test]
fn live_reconnect_refetches_rest_history_and_heals_bars_closed_during_outage() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 4 * MINUTE;
    let server = RangeHistoryServer::start(history_rows(base, 2), 0);
    let t2 = base + 2 * MINUTE;
    let t3 = base + 3 * MINUTE;
    let t4 = base + 4 * MINUTE;
    let ws = MockWsServer::start(vec![
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t2, 130.0, 131.0, 129.0, 130.5, 3.0, false,
            )),
            WsStep::Sleep(150),
            WsStep::CloseAbrupt,
        ],
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", t4, 136.0, 141.0, 135.5, 140.5, 9.0, false,
            )),
            WsStep::Sleep(1500),
        ],
    ]);
    let mut options = live_options();
    options.backoff_base_ms = 350;
    options.backoff_max_ms = 600;
    let provider = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut t = launch_live(&root, 2, provider, options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    // Initial history (t0, t1) + forming t2 from the live socket.
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_forming(0).map(|bar| bar.time()) == Some(t2)
    });
    assert_eq!(t.app.pane_bar_count(0), 2);

    // While the socket is down (reconnect backoff), bars t2 and t3 close on the venue and show
    // up in REST history.
    {
        let mut rows = server.rows.lock().expect("rows");
        rows.push((t2, 130.0, 132.0, 129.5, 131.0, 5.0));
        rows.push((t3, 131.0, 135.0, 130.5, 134.0, 6.0));
    }

    // Reconnect: REST gap refetch runs on its own worker and merges asynchronously, while the
    // resubscribed socket resumes with forming t4.
    wait_live_condition(&mut t, Duration::from_secs(12), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_bar_count(0) == 4
            && app.app.pane_forming(0).map(|bar| bar.close()) == Some(140.5)
            && ws.connection_count() >= 2
    });
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert_eq!(times, vec![base, base + MINUTE, t2, t3]);
    assert!(
        times.windows(2).all(|pair| pair[0] < pair[1]),
        "strictly ascending, no duplicates or reordering: {times:?}"
    );
    assert_eq!(
        series.bars[2].close(),
        131.0,
        "bar closed during the outage came from the REST refetch"
    );
    assert_eq!(series.bars[3].close(), 134.0);
    assert!(series.bars.iter().all(|bar| {
        bar.open().is_finite()
            && bar.high().is_finite()
            && bar.low().is_finite()
            && bar.close().is_finite()
            && bar.volume().is_finite()
    }));
    let forming = series
        .forming
        .expect("forming re-established after reconnect");
    assert_eq!(forming.time(), t4);
    assert_eq!(forming.close(), 140.5);
    assert_eq!(t.app.pane_forming(0).map(|bar| bar.time()), Some(t4));

    // The reconnect refetch requested a limit covering the bars that should have closed since
    // the last known closed bar (t1) up to the app clock, plus margin.
    let expected_missing = ((START_TIME_MS - (base + MINUTE)) / MINUTE) as usize;
    let requests = server.requests.lock().expect("requests").clone();
    let newest_fixture_time = (t3 + MINUTE) as u64;
    // Initial loads and reconnect refetches target "now" (endTime = wall clock, newer than any
    // fixture row); older-history pages pass a cutoff at or before the newest loaded bar.
    let refetch = requests
        .iter()
        .filter(|target| {
            query_number(target, "endTime").is_some_and(|end| end > newest_fixture_time)
        })
        .filter_map(|target| query_number(target, "limit"))
        .max()
        .unwrap_or_else(|| panic!("no recent-history refetch request in {requests:?}"));
    assert!(
        refetch > expected_missing as u64,
        "refetch limit {refetch} covers missing bars {expected_missing} plus margin; requests: {requests:?}"
    );
    assert!(
        requests.len() >= 3,
        "initial load, reconnect refetch and its older-page check were issued: {requests:?}"
    );
    // Closed history never rewrites existing bars: merges keep prior values.
    let transitions: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(transitions.contains(&"RECONNECTING"), "{transitions:?}");
}

#[test]
fn initial_open_gap_refetch_heals_bar_closed_between_history_snapshot_and_socket_subscribe() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    // Initial REST snapshot: t0, t1 (last closed bar open time t1 = floor - 2 min). At the app
    // clock (floor + 5 s) more than one bar should already have closed since t1, so the
    // first-open gap check must refetch. t2 is appended after the snapshot is taken and is
    // never sent over the mock WebSocket, so only the initial-open gap heal can restore it.
    let base = floor - 3 * MINUTE;
    let t1 = base + MINUTE;
    let t2 = base + 2 * MINUTE;
    assert_eq!(t2, floor - MINUTE);
    let server = RangeHistoryServer::start(history_rows(base, 2), 0);
    // Emulated link latency delays the initial REST response while the socket connects early.
    server.latency_ms.store(200, Ordering::SeqCst);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(8_000)]]);
    let provider = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options();
    options.stale_after_ms = 600_000;
    let mut t = launch_live(&root, 2, provider, options, None);
    t.choose_dropdown(ids::top_venue(), 1);

    // Wait until the mock server has received the initial history request (and snapshotted the
    // two rows), then let bar t2 close on the venue while the delayed response is in flight.
    let deadline = Instant::now() + Duration::from_secs(5);
    while kline_requests(&server).is_empty() {
        t.frame();
        assert!(
            Instant::now() < deadline,
            "initial history request was not recorded"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    server
        .rows
        .lock()
        .expect("rows")
        .push((t2, 150.0, 152.0, 149.0, 151.0, 7.0));

    // The initial REST response was snapshotted before t2 existed and the socket never sends
    // t2, so reaching three bars proves the initial-open gap refetch healed the missing bar.
    wait_live_condition(&mut t, Duration::from_secs(8), |app| {
        app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == 3
            && app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert_eq!(times, vec![base, t1, t2]);
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        series.bars[2].close(),
        151.0,
        "t2 came from the initial-open REST gap refetch"
    );
    assert!(ws.connection_count() >= 1);

    // The first-open gap refetch is a second as-of-now kline request with a small limit covering
    // the bars expected to have closed since t1 plus the margin (not the 299-bar initial batch).
    let requests = kline_requests(&server);
    assert!(
        requests.len() >= 2,
        "initial request and initial-open gap refetch were issued: {requests:?}"
    );
    let expected_missing = ((START_TIME_MS - t1) / MINUTE) as u64;
    let newest_fixture_time = (t2 + MINUTE) as u64;
    let gap_limit = requests
        .iter()
        .filter(|target| {
            query_number(target, "endTime").is_some_and(|end| end > newest_fixture_time)
        })
        .filter_map(|target| query_number(target, "limit"))
        .filter(|limit| *limit < LIVE_INITIAL_HISTORY_BARS as u64)
        .max()
        .unwrap_or_else(|| panic!("no small-limit as-of-now gap refetch request in {requests:?}"));
    assert!(
        gap_limit > expected_missing,
        "gap refetch limit {gap_limit} covers missing bars {expected_missing} plus margin; requests: {requests:?}"
    );
}

#[test]
fn early_live_then_disconnect_before_delayed_history_never_shows_live() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let base = floor - MINUTE;
    let server = RangeHistoryServer::start(history_rows(base, 2), 0);
    server.latency_ms.store(200, Ordering::SeqCst);
    // First socket connects, sends an early forming tick, reports LIVE and closes while the
    // delayed history is still in flight; every later handshake is rejected so the socket stays
    // in reconnect backoff well past the history result. History must land as RECONNECTING
    // (even though the drained early tick is applied first) and never replay the stale pending
    // LIVE.
    let forming_time = base + 2 * MINUTE;
    let ws = MockWsServer::start_with_fallback(
        vec![vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT",
                "1m",
                forming_time,
                176.0,
                178.0,
                175.0,
                177.0,
                2.0,
                false,
            )),
            WsStep::Sleep(20),
            WsStep::CloseFrame,
        ]],
        vec![WsStep::RejectHandshake],
    );
    let provider = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options();
    options.backoff_base_ms = 100;
    options.backoff_max_ms = 100;
    let mut t = launch_live(&root, 2, provider, options, None);
    t.choose_dropdown(ids::top_venue(), 1);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        let state = t.app.pane_feed_state(0).cloned();
        let loaded = t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 2;
        assert_ne!(
            state,
            Some(PaneFeedState::Live),
            "pane must never show LIVE while the socket is down or in reconnect backoff"
        );
        if loaded {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "delayed history never landed: state={state:?} bars={}",
            t.app.pane_bar_count(0)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    // Pump frames until the first reconnect attempt has reached the server (the mock rejects
    // every later handshake); under load the attempt may register after history lands. The
    // pane stays RECONNECTING throughout and must never show LIVE.
    let reconnect_deadline = Instant::now() + Duration::from_secs(10);
    while ws.connection_count() < 2 {
        t.frame();
        let state = t.app.pane_feed_state(0).cloned();
        assert!(
            matches!(
                state,
                Some(PaneFeedState::Connecting | PaneFeedState::Reconnecting { .. })
            ),
            "pane stays Connecting/RECONNECTING and never LIVE while waiting for the reconnect attempt: {state:?}"
        );
        assert!(
            Instant::now() < reconnect_deadline,
            "reconnect attempt never reached the server: connections={} state={state:?}",
            ws.connection_count()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(ws.connection_count() >= 2, "reconnect attempts ran");
    // Sample frames across the backoff window: the latest socket state (RECONNECTING) must win
    // over both the stale pending LIVE and the Connecting reset from applying history.
    for _ in 0..15 {
        t.frame();
        let state = t.app.pane_feed_state(0).cloned();
        assert!(
            matches!(state, Some(PaneFeedState::Reconnecting { .. })),
            "history applied while the socket backs off stays RECONNECTING: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), 2);
    assert_eq!(
        t.app.pane_forming(0).map(|bar| bar.time()),
        Some(forming_time),
        "the early buffered forming tick was drained on history apply"
    );
    assert_eq!(t.app.pane_forming(0).map(|bar| bar.close()), Some(177.0));
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(labels.contains(&"RECONNECTING"), "{labels:?}");
    assert!(
        !labels.contains(&"LIVE"),
        "stale pending LIVE was never applied: {labels:?}"
    );
}

#[test]
fn live_initial_history_is_small_and_scroll_left_pages_older_bars_until_exhausted() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    // Initial batch + four full older-history pages: the fourth page fills the fixture exactly,
    // so one further pan issues a single exhausted-history probe.
    let total_rows = LIVE_INITIAL_HISTORY_BARS + 4 * LIVE_OLDER_HISTORY_BARS;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    // Slow older pages (endTime requests) prove the first paint never waits for them.
    let older_delay_ms = 700;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), older_delay_ms);
    let last_time = start + (total_rows as i64 - 1) * MINUTE;
    let forming_time = last_time + MINUTE;
    // The live socket establishes a forming bar that must survive every history prepend.
    let ws = MockWsServer::start(vec![vec![
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            160.0,
            161.0,
            159.5,
            160.5,
            4.0,
            false,
        )),
        WsStep::Sleep(8000),
    ]]);
    let provider = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options();
    options.stale_after_ms = 600_000;
    let mut t = launch_live(&root, total_rows, provider, options, None);

    let select_started = Instant::now();
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
    });
    let first_paint = select_started.elapsed();
    eprintln!(
        "live first batch (mock HTTP+WS, debug test binary): first_paint_ms={:.1}",
        first_paint.as_secs_f64() * 1000.0
    );
    let initial_requests = kline_requests(&server);
    // Structural proof that the first paint never waited for older-history pagination: the
    // only kline request is the as-of-now initial batch asserted below (no older page was
    // requested before paint), while every older page the test later requests is delayed by
    // older_delay_ms. A generous wall-clock ceiling still catches stalls without flaking under
    // parallel workspace test load (the previous < older_delay_ms bound once tripped at 1.5 s
    // on a loaded shared runner).
    assert!(
        first_paint < Duration::from_secs(5),
        "first live batch painted in {first_paint:?}; requests: {initial_requests:?}"
    );
    {
        let requests = initial_requests;
        assert_eq!(
            requests.len(),
            1,
            "initial load uses exactly one small history request, no older pages yet: {requests:?}"
        );
        assert_eq!(
            query_number(&requests[0], "limit"),
            Some(LIVE_INITIAL_HISTORY_BARS as u64 + 1),
            "Binance adapter requests limit + 1 page slot: {}",
            requests[0]
        );
        assert!(
            query_number(&requests[0], "endTime").is_some_and(|end| end > last_time as u64),
            "first request is as-of-now (wall clock), not an older-history cutoff: {}",
            requests[0]
        );
    }
    let first_time = last_time - (LIVE_INITIAL_HISTORY_BARS as i64 - 1) * MINUTE;
    assert_eq!(
        t.app.pane_chart(0).expect("chart").panes[0].series.bars[0].time(),
        first_time
    );
    // Wait for the live forming bar and attach an SMA overlay study so both can be checked
    // across every older-history prepend.
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app
            .pane_forming(0)
            .is_some_and(|bar| bar.time() == forming_time && (bar.close() - 160.5).abs() < 1e-9)
    });
    assert!(t.app.run_command(&study_add_command("sma")));
    wait_live_condition(&mut t, Duration::from_secs(25), |app| {
        let studies = app.app.pane_studies(0);
        studies.len() == 1
            && studies[0].status == StudyStatus::Ready
            && studies[0]
                .plot_values("sma")
                .is_some_and(|values| values.len() == LIVE_INITIAL_HISTORY_BARS)
    });

    // Pan to the left edge four times: each triggers one older page of 500 bars.
    let mut expected_total = LIVE_INITIAL_HISTORY_BARS;
    for page in 0..4usize {
        drag_chart_by(&mut t, 4000.0);
        let after_drag = t.app.pane_chart(0).expect("chart").panes[0].time_scale;
        // Next frame renders the "Loading older..." state while the slow page is in flight.
        t.frame();
        if page == 0 {
            assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
            assert_eq!(
                t.app.pane_bar_count(0),
                LIVE_INITIAL_HISTORY_BARS,
                "pane keeps rendering loaded bars while older history is pending"
            );
            let text = t.semantics_text();
            assert!(
                text.contains("Loading older..."),
                "loading-older status is visible: {text}"
            );
        }
        let new_total = expected_total + LIVE_OLDER_HISTORY_BARS;
        // The page arrives, the pane is recomputed (SMA Ready over the new bar count with the
        // value for the prepended series), and the forming bar survives unchanged.
        wait_live_condition(&mut t, Duration::from_secs(25), |app| {
            let chart = app.app.pane_chart(0).expect("chart");
            let bars_ok = chart.panes[0].series.bars.len() == new_total;
            let forming_ok = app.app.pane_forming(0).is_some_and(|bar| {
                bar.time() == forming_time && (bar.close() - 160.5).abs() < 1e-9
            }) && chart.panes[0].series.forming.is_some_and(|bar| {
                bar.time() == forming_time && (bar.close() - 160.5).abs() < 1e-9
            });
            let studies = app.app.pane_studies(0);
            // Closes are 100 + global row index, so the last bar is always row total_rows-1.
            let expected_sma = 90.5 + (total_rows - 1) as f64;
            let study_ok = studies.len() == 1
                && studies[0].status == StudyStatus::Ready
                && studies[0].plot_values("sma").is_some_and(|values| {
                    values.len() == new_total && (values[new_total - 1] - expected_sma).abs() < 1e-9
                });
            bars_ok && forming_ok && study_ok
        });
        expected_total = new_total;
        let after_merge = t.app.pane_chart(0).expect("chart").panes[0].time_scale;
        assert!(
            (after_merge.bar_width - after_drag.bar_width).abs() < 1e-6,
            "bar width preserved across prepend"
        );
        assert!(
            (after_merge.right_offset - after_drag.right_offset).abs() < 1e-6,
            "viewport/right edge preserved across prepend: drag {} merge {}",
            after_drag.right_offset,
            after_merge.right_offset
        );
        // Older bars are prepended: the oldest loaded bar moves back by one page.
        let oldest = t.app.pane_chart(0).expect("chart").panes[0].series.bars[0].time();
        assert_eq!(
            oldest,
            first_time - (page as i64 + 1) * (LIVE_OLDER_HISTORY_BARS as i64) * MINUTE
        );
        let text = t.semantics_text();
        assert!(
            !text.contains("Loading older..."),
            "status cleared after page: {text}"
        );
    }
    assert_eq!(expected_total, total_rows);

    // One more pan to the left requests past the venue's oldest row: the server has nothing
    // older (only the cutoff bucket, returned as a provisional forming update), so no closed
    // bars are added and pagination is marked exhausted.
    let requests_before = kline_requests(&server).len();
    drag_chart_by(&mut t, 4000.0);
    t.frame();
    std::thread::sleep(Duration::from_millis(older_delay_ms + 250));
    t.frame_n(4);
    let exhausted_requests = kline_requests(&server);
    assert_eq!(
        exhausted_requests.len(),
        requests_before + 1,
        "one exhausted-history probe request: {exhausted_requests:?}"
    );
    let probe_request = exhausted_requests.last().expect("probe request");
    assert_eq!(
        query_number(probe_request, "endTime"),
        Some(start as u64),
        "cutoff is the oldest loaded bar: {probe_request}"
    );
    assert_eq!(
        t.app.pane_bar_count(0),
        total_rows,
        "an exhausted probe adds no bars"
    );
    // Further drags to the left send no more requests once history is exhausted.
    drag_chart_by(&mut t, 4000.0);
    t.frame();
    std::thread::sleep(Duration::from_millis(older_delay_ms + 150));
    t.frame_n(4);
    assert_eq!(
        kline_requests(&server).len(),
        exhausted_requests.len(),
        "exhausted history stops further older-history requests"
    );

    // Final history is continuous, sorted, unique and complete.
    let bars = &t.app.pane_chart(0).expect("chart").panes[0].series.bars;
    assert_eq!(bars.len(), total_rows);
    for (index, bar) in bars.iter().enumerate() {
        assert_eq!(bar.time(), start + index as i64 * MINUTE, "bar {index}");
        assert!(
            (bar.close() - (100.0 + index as f64)).abs() < 1e-9,
            "bar {index} close {}",
            bar.close()
        );
        if index > 0 {
            assert!(bars[index - 1].time() < bar.time(), "strictly ascending");
        }
    }
    // The forming bar and the SMA study (recomputed over all 2,500 bars) survived the whole
    // pagination sequence and the exhausted probe.
    assert_eq!(t.app.pane_bar_count(0), total_rows);
    assert_eq!(
        t.app.pane_forming(0).map(|bar| (bar.time(), bar.close())),
        Some((forming_time, 160.5))
    );
    let chart = t.app.pane_chart(0).expect("chart");
    assert!(
        chart.panes[0]
            .series
            .forming
            .is_some_and(|bar| bar.time() == forming_time && (bar.close() - 160.5).abs() < 1e-9)
    );
    let studies = t.app.pane_studies(0);
    assert_eq!(studies.len(), 1);
    assert_eq!(studies[0].status, StudyStatus::Ready);
    let sma = studies[0].plot_values("sma").expect("SMA ready values");
    assert_eq!(sma.len(), total_rows);
    assert!((sma[total_rows - 1] - (90.5 + (total_rows - 1) as f64)).abs() < 1e-9);
    // Loading + 4 pages + one exhausted probe = 6 history requests in total.
    assert_eq!(exhausted_requests.len(), 1 + 4 + 1);
}

/// Opt-in real-endpoint timing probe for the live first history batch (issue #52).
///
/// Run with `OCHART_LIVE_SMOKE=1 cargo test -p ochart --test live_feed_flows
/// live_first_batch_real_venues_timing -- --ignored --nocapture`. Fetches Binance BTCUSDT 1m
/// and Coinbase BTC-USD 1m `LIVE_INITIAL_HISTORY_BARS` bars twice through the production
/// adapters and prints only counts and timings - never prices, payloads or files.
#[test]
#[ignore = "contacts public venue endpoints; run with OCHART_LIVE_SMOKE=1 --ignored --nocapture"]
fn live_first_batch_real_venues_timing() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        eprintln!("OCHART_LIVE_SMOKE!=1; skipping real-endpoint first-batch timing probe");
        return;
    }
    let binance = BinanceAdapter::new().expect("binance adapter");
    let coinbase = CoinbaseAdapter::new().expect("coinbase adapter");
    let client = HttpClient::new();
    let venues: [(Arc<dyn VenueAdapter>, &str, &str); 2] = [
        (Arc::new(binance), "BINANCE", "BTCUSDT"),
        (Arc::new(coinbase), "COINBASE", "BTC-USD"),
    ];
    for (adapter, venue, symbol) in venues {
        let series = SeriesKey::new(venue, symbol, Timeframe::M1).expect("series");
        for run in 1..=2 {
            let cancel = CancelToken::new();
            let started = Instant::now();
            let result =
                adapter.fetch_history(&client, &series, LIVE_INITIAL_HISTORY_BARS, None, &cancel);
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            match result {
                Ok(updates) => {
                    let closed = updates.iter().filter(|update| !update.is_forming()).count();
                    let forming = updates.iter().filter(|update| update.is_forming()).count();
                    let times: Vec<i64> = updates
                        .iter()
                        .filter_map(|update| match update {
                            BarUpdate::Closed(_, bar) => Some(bar.time()),
                            _ => None,
                        })
                        .collect();
                    let contiguous = times.windows(2).all(|pair| pair[1] - pair[0] == MINUTE);
                    eprintln!(
                        "live first batch (real endpoint) run={run} venue={venue} symbol={symbol} tf=1m requested={} closed={closed} forming={forming} contiguous={contiguous} elapsed_ms={elapsed_ms:.1}",
                        LIVE_INITIAL_HISTORY_BARS
                    );
                }
                Err(error) => eprintln!(
                    "live first batch (real endpoint) run={run} venue={venue} failed after {elapsed_ms:.1} ms: {}",
                    error.message()
                ),
            }
        }
    }
}

#[test]
fn older_history_failure_backs_off_exponentially_and_recovers() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(8000)]]);
    let provider = MockProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let mut options = live_options();
    options.stale_after_ms = 600_000;
    let mut t = launch_live(&root, total_rows, provider, options, None);
    t.choose_dropdown(ids::top_venue(), 1);
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && app.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && app.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
    });
    let requests = |server: &RangeHistoryServer| kline_requests(server).len();
    assert_eq!(requests(&server), 1);
    server.fail_older.store(true, Ordering::SeqCst);

    // Panning to the left edge starts one older-history fetch, which fails (HTTP 500).
    drag_chart_by(&mut t, 4000.0);
    t.frame();
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app
            .pane_feed_error(0)
            .is_some_and(|error| error.contains("older history fetch failed"))
    });
    t.frame_n(3);
    assert_eq!(requests(&server), 2, "one failed older-history request");
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    let text = t.semantics_text();
    assert!(
        !text.contains("Loading older..."),
        "failed page clears the loading status: {text}"
    );

    // While the left edge stays visible and the clock does not advance, no new worker request
    // is spawned (without the cooldown this used to spawn one per frame, ~60/s).
    for _ in 0..15 {
        t.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(requests(&server), 2, "no retry inside the cooldown");

    // First failure backs off 2 s: still inside after 1.5 s, retried once past 2 s.
    t.advance_ms(1_500);
    t.frame_n(6);
    assert_eq!(requests(&server), 2, "still cooling down at 1.5 s");
    t.advance_ms(700); // 2.2 s after the failure
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        t.frame();
        if requests(&server) >= 3 {
            break;
        }
        assert!(
            Instant::now() <= deadline,
            "first older-history retry did not run after the 2 s cooldown"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    // Process the second failure (consecutive retries now back off 4 s).
    t.frame_n(6);
    assert_eq!(requests(&server), 3);

    t.advance_ms(3_000);
    t.frame_n(6);
    assert_eq!(requests(&server), 3, "3 s is still inside the 4 s backoff");
    t.advance_ms(1_200); // 4.2 s after the second failure
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        t.frame();
        if requests(&server) >= 4 {
            break;
        }
        assert!(
            Instant::now() <= deadline,
            "second older-history retry did not run after the 4 s backoff"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    t.frame_n(6);
    assert_eq!(requests(&server), 4);

    // Third failure backs off 8 s. Clear the server failure and prove recovery after it: the
    // next page loads, the error clears and normal pagination continues.
    server.fail_older.store(false, Ordering::SeqCst);
    t.advance_ms(5_000);
    t.frame_n(6);
    assert_eq!(requests(&server), 4, "5 s is still inside the 8 s backoff");
    t.advance_ms(3_200); // 8.2 s after the third failure
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS + LIVE_OLDER_HISTORY_BARS
            && app.app.pane_feed_error(0).is_none()
    });
    assert_eq!(requests(&server), 5, "recovered page used one request");
    // A successful page resets the backoff; the next pan retries immediately.
    drag_chart_by(&mut t, 4000.0);
    wait_live_condition(&mut t, Duration::from_secs(10), |app| {
        app.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS + 2 * LIVE_OLDER_HISTORY_BARS
    });
    assert_eq!(requests(&server), 6);
}
