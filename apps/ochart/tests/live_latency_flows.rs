//! Live-data latency acceptance harness (issue #57).
//!
//! Deterministic mock-server tests (local 127.0.0.1 HTTP + WebSocket, injected artificial link
//! latency) assert the budgets with generous ceilings:
//! - uncached first candle <= 2 s (history + refresh + socket start),
//! - cached first candle <= 1 s (same-frame paint from memory/disk cache),
//! - source WebSocket send -> chart shows the updated forming/closed candle <= 500 ms,
//!   plus cached offline behavior on refresh failure, restart persistence and TTL expiry.
//!
//! The opt-in ignored test `real_venues_first_paint_latency` runs the same app-level flows
//! against the seven real public wave-1 venues (needs `OCHART_LIVE_SMOKE=1`) and prints only
//! counts and timings - never prices or payloads.

mod common;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::mocks::{MockWsServer, RangeHistoryServer, WsStep, binance_ws_kline};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::commands::study_add_command;
use ochart::ids;
use ochart::live_feed::{AdapterProvider, LIVE_INITIAL_HISTORY_BARS, LiveFeedOptions};
use ochart::state::{AppOptions, FeedState, PaneFeedState, PaneLoadState};
use ochart::studies::StudyStatus;
use ochart_adapters::{BinanceAdapter, VenueAdapter};
use ochart_core::{ClosedBar, Timeframe};
use ochart_indicators::BuiltinCatalog;
use ochart_platform::{InputEvent, Modifiers, MouseButton};
use ochart_render::DisplayItem;

const MINUTE: i64 = 60_000;
/// Mirrors `ochart::history_cache::HISTORY_CACHE_TTL_MS` (24 h) so this harness also compiles
/// unchanged against older revisions for before/after comparisons.
const HISTORY_CACHE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const CACHE_DIR_NAME: &str = "live-cache";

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

fn launch_mock(root: &TestRoot, provider: MockProvider) -> TestApp {
    let app = App::open(
        AppOptions::headless(root.path())
            .with_demo_bars(8)
            .with_adapter_provider(Arc::new(provider))
            .with_live_feed_options(live_options()),
    )
    .expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn provider(history: &RangeHistoryServer, ws: &MockWsServer) -> MockProvider {
    MockProvider {
        rest: history.base_url.clone(),
        ws: ws.url.clone(),
    }
}

/// All `/api/v3/klines` targets recorded by the Binance-shaped range server (the venue picker
/// also triggers a background symbol-catalog /api/v3/exchangeInfo request).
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

fn cache_files(root: &TestRoot) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root.workspace_dir().join(CACHE_DIR_NAME))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| name.ends_with(".cache"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Renders frames until `predicate` holds, returning milliseconds since `started`.
fn wait_ms(
    t: &mut TestApp,
    started: Instant,
    timeout: Duration,
    label: &str,
    mut predicate: impl FnMut(&TestApp) -> bool,
) -> f64 {
    let deadline = Instant::now() + timeout;
    loop {
        t.frame();
        if predicate(t) {
            return started.elapsed().as_secs_f64() * 1000.0;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {label} after {:.1} ms: state={:?} load={:?} bars={} forming={:?} error={:?}",
            started.elapsed().as_secs_f64() * 1000.0,
            t.app.pane_feed_state(0),
            t.app.pane_load_state(0),
            t.app.pane_bar_count(0),
            t.app.pane_forming(0).map(|bar| bar.close()),
            t.app.pane_feed_error(0),
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait_cache_files(t: &mut TestApp, root: &TestRoot, min_count: usize) {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        t.frame();
        if cache_files(root).len() >= min_count {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "cache files never appeared under {}: {:?}",
            root.workspace_dir().join(CACHE_DIR_NAME).display(),
            cache_files(root)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Pumps frames until the mock WebSocket script records `label`, then returns its instant.
fn wait_mark(t: &mut TestApp, ws: &MockWsServer, label: &str) -> Instant {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        t.frame();
        if let Some((_, at)) = ws
            .marks
            .lock()
            .expect("marks")
            .iter()
            .find(|(name, _)| name == label)
        {
            return *at;
        }
        assert!(
            Instant::now() < deadline,
            "mark '{label}' was never recorded: {:?}",
            ws.marks.lock().expect("marks").clone()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn loaded_with(count: usize) -> impl FnMut(&TestApp) -> bool {
    move |t| {
        t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded) && t.app.pane_bar_count(0) == count
    }
}

fn is_live(t: &TestApp) -> bool {
    t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
}

#[test]
fn mock_first_paint_cached_and_uncached_within_budgets() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    server.latency_ms.store(100, Ordering::SeqCst);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(20_000)]]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Demo));

    // Uncached: venue selection -> 299 closed bars from one REST page (artificial 100 ms link).
    let started = Instant::now();
    t.choose_dropdown(ids::top_venue(), 1);
    let uncached_paint_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "uncached first paint",
        loaded_with(LIVE_INITIAL_HISTORY_BARS),
    );
    assert_eq!(
        kline_requests(&server).len(),
        1,
        "first batch fits one REST request: {:?}",
        kline_requests(&server)
    );
    let uncached_live_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "uncached Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 100 ms link latency, debug test binary): uncached_first_paint_ms={uncached_paint_ms:.1} uncached_live_ms={uncached_live_ms:.1} requests=1"
    );
    assert!(
        uncached_paint_ms < 2_000.0,
        "uncached first candle budget 2 s exceeded: {uncached_paint_ms:.1} ms"
    );
    wait_cache_files(&mut t, &root, 1);

    // Leave to the demo feed so the revisit starts from an empty pane.
    t.choose_dropdown(ids::top_venue(), 0);
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore",
        loaded_with(8),
    );

    // Cached revisit in the same app (in-memory cache): the bars paint in the same frame as the
    // selection with an explicit CONNECTING state (never LIVE) while the refresh runs.
    let started = Instant::now();
    t.choose_dropdown(ids::top_venue(), 1);
    let cached_memory_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&PaneLoadState::Loaded),
        "cached bars painted during the selection frame"
    );
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(
        t.app.pane_feed_state(0),
        Some(&PaneFeedState::Connecting),
        "cached preview is explicitly CONNECTING, not LIVE"
    );
    let cached_memory_live_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "cached memory Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 100 ms link latency, debug test binary): cached_memory_paint_ms={cached_memory_paint_ms:.1} cached_memory_live_ms={cached_memory_live_ms:.1}"
    );
    assert!(
        cached_memory_paint_ms < 1_000.0,
        "cached first candle budget 1 s exceeded: {cached_memory_paint_ms:.1} ms"
    );
    assert!(
        cached_memory_live_ms < 1_000.0,
        "cached refresh should still land within 1 s at 100 ms link latency: {cached_memory_live_ms:.1} ms"
    );

    // Leave the pane on the demo feed so the workspace snapshot restores a demo pane; the
    // live history cache file stays on disk for the next app instance.
    t.choose_dropdown(ids::top_venue(), 0);
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore before restart",
        loaded_with(8),
    );
    // Restart persistence: a new App on the same root loads the cache file at open and paints
    // cached bars in the selection frame before the network refresh finishes.
    drop(t);
    let mut t = launch_mock(&root, provider(&server, &ws));
    let started = Instant::now();
    t.choose_dropdown(ids::top_venue(), 1);
    let cached_restart_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Connecting));
    assert!(
        t.app.load_warnings().is_empty(),
        "valid cache produced no load warnings: {:?}",
        t.app.load_warnings()
    );
    let cached_restart_live_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "cached restart Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 100 ms link latency, debug test binary): cached_restart_paint_ms={cached_restart_paint_ms:.1} cached_restart_live_ms={cached_restart_live_ms:.1}"
    );
    assert!(
        cached_restart_paint_ms < 1_000.0,
        "cached restart first candle budget 1 s exceeded: {cached_restart_paint_ms:.1} ms"
    );
}

#[test]
fn mock_switch_symbol_and_timeframe_cached_and_uncached_within_budgets() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    server.latency_ms.store(120, Ordering::SeqCst);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(20_000)]]);
    let mut t = launch_mock(&root, provider(&server, &ws));

    // Initial load (setup).
    t.app.set_pane_venue("BINANCE");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "initial load",
        loaded_with(LIVE_INITIAL_HISTORY_BARS),
    );
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "initial Live",
        is_live,
    );

    // Uncached symbol switch (1m BTCUSDT -> ETHUSDT): network-bound.
    let started = Instant::now();
    assert!(t.app.set_pane_symbol("ETHUSDT"));
    t.frame();
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&PaneLoadState::Loading),
        "uncached symbol switch shows Loading while fetching"
    );
    let uncached_symbol_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "uncached symbol switch",
        loaded_with(LIVE_INITIAL_HISTORY_BARS),
    );
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "ETHUSDT Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 120 ms link latency, debug test binary): uncached_symbol_switch_paint_ms={uncached_symbol_ms:.1}"
    );
    assert!(
        uncached_symbol_ms < 2_000.0,
        "uncached symbol switch budget 2 s exceeded: {uncached_symbol_ms:.1} ms"
    );

    // Cached revisit: switch back to the earlier symbol (memory cache hit, refresh still runs).
    let started = Instant::now();
    assert!(t.app.set_pane_symbol("BTCUSDT"));
    t.frame();
    let cached_symbol_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Connecting));
    let cached_symbol_live_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "cached revisit Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 120 ms link latency, debug test binary): cached_symbol_revisit_paint_ms={cached_symbol_paint_ms:.1} cached_symbol_revisit_live_ms={cached_symbol_live_ms:.1}"
    );
    assert!(cached_symbol_paint_ms < 1_000.0);
    assert!(cached_symbol_live_ms < 1_000.0);

    // Native 5m candles are aligned to 5-minute UTC buckets: reshape the fixture rows to 5m
    // spacing before the timeframe switch (the 1m cache entry stays keyed separately).
    let floor5 = floor - floor.rem_euclid(5 * MINUTE);
    let rows_5m: Vec<(i64, f64, f64, f64, f64, f64)> = (0..500usize)
        .map(|index| {
            let close = 200.0 + index as f64;
            (
                floor5 - (499 - index as i64) * 5 * MINUTE,
                close,
                close + 1.0,
                close - 1.0,
                close,
                10.0,
            )
        })
        .collect();
    *server.rows.lock().expect("rows") = rows_5m;

    // Uncached timeframe switch 1m -> 5m.
    let started = Instant::now();
    assert!(t.app.set_active_pane_timeframe(Timeframe::M5));
    t.frame();
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loading));
    let uncached_tf_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "uncached timeframe switch",
        |t| t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded) && t.app.pane_bar_count(0) > 0,
    );
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "5m Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 120 ms link latency, debug test binary): uncached_timeframe_switch_paint_ms={uncached_tf_ms:.1} bars={}",
        t.app.pane_bar_count(0)
    );
    assert!(
        uncached_tf_ms < 2_000.0,
        "uncached timeframe switch budget 2 s exceeded: {uncached_tf_ms:.1} ms"
    );

    // Cached timeframe switch back 5m -> 1m (BTCUSDT 1m cached earlier).
    let started = Instant::now();
    assert!(t.app.set_active_pane_timeframe(Timeframe::M1));
    t.frame();
    let cached_tf_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Connecting));
    let cached_tf_live_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "cached timeframe Live",
        is_live,
    );
    eprintln!(
        "live latency (mock, 120 ms link latency, debug test binary): cached_timeframe_revisit_paint_ms={cached_tf_paint_ms:.1} cached_timeframe_revisit_live_ms={cached_tf_live_ms:.1}"
    );
    assert!(cached_tf_paint_ms < 1_000.0);
    assert!(cached_tf_live_ms < 1_000.0);
}

#[test]
fn mock_ws_send_to_chart_latency_and_early_update_buffering() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let last_closed = floor;
    let next_bar = last_closed + MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    let ws = MockWsServer::start(vec![
        // Connection 1 (uncached): an early forming tick at connect (buffered until history
        // lands), then timed forming and closed updates.
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 199.0, 200.5, 198.5, 200.0, 2.0, false,
            )),
            WsStep::Sleep(500),
            WsStep::Mark(String::from("forming_tick")),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 199.0, 201.5, 198.5, 201.0, 3.0, false,
            )),
            WsStep::Sleep(500),
            WsStep::Mark(String::from("closed_tick")),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 199.0, 202.5, 198.5, 202.0, 4.0, true,
            )),
            WsStep::Sleep(20_000),
        ],
        // Connection 2 (cached revisit, 100 ms refresh): early forming ticks arrive before the
        // history refresh lands and must be buffered, then a timed tick after Live.
        vec![
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 210.0, 230.5, 209.5, 230.0, 5.0, false,
            )),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 210.0, 231.5, 209.5, 231.0, 6.0, false,
            )),
            WsStep::Sleep(400),
            WsStep::Mark(String::from("cached_tick")),
            WsStep::Text(binance_ws_kline(
                "BTCUSDT", "1m", next_bar, 210.0, 232.5, 209.5, 232.0, 7.0, false,
            )),
            WsStep::Sleep(20_000),
        ],
    ]);
    let mut t = launch_mock(&root, provider(&server, &ws));

    // Uncached path: WS send -> chart shows forming update.
    t.app.set_pane_venue("BINANCE");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "uncached history + early forming tick",
        |t| {
            t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
                && t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
                && is_live(t)
                && t.app.pane_forming(0).map(|bar| bar.close()) == Some(200.0)
        },
    );
    let forming_mark = wait_mark(&mut t, &ws, "forming_tick");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(4),
        "forming tick 201",
        |t| t.app.pane_forming(0).map(|bar| bar.close()) == Some(201.0),
    );
    let uncached_forming_ms = Instant::now().duration_since(forming_mark).as_secs_f64() * 1000.0;
    let closed_mark = wait_mark(&mut t, &ws, "closed_tick");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(4),
        "closed tick 202",
        |t| {
            t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS + 1
                && t.app.pane_chart(0).is_some_and(|chart| {
                    chart.panes[0].series.bars.last().is_some_and(|bar| {
                        bar.time() == next_bar && (bar.close() - 202.0).abs() < 1e-9
                    }) && chart.panes[0].series.forming.is_none()
                })
        },
    );
    let uncached_closed_ms = Instant::now().duration_since(closed_mark).as_secs_f64() * 1000.0;
    eprintln!(
        "live latency (mock, debug test binary): uncached_ws_send_to_forming_ms={uncached_forming_ms:.1} uncached_ws_send_to_closed_ms={uncached_closed_ms:.1}"
    );
    assert!(
        uncached_forming_ms < 500.0,
        "live update budget 500 ms exceeded (forming): {uncached_forming_ms:.1} ms"
    );
    assert!(
        uncached_closed_ms < 500.0,
        "live update budget 500 ms exceeded (closed): {uncached_closed_ms:.1} ms"
    );

    // Cached path: paint cached bars immediately, buffer early socket updates until the 100 ms
    // refresh lands, then measure a post-Live update.
    server.latency_ms.store(100, Ordering::SeqCst);
    t.app.set_pane_venue("DEMO");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore",
        loaded_with(8),
    );
    let started = Instant::now();
    t.app.set_pane_venue("BINANCE");
    t.frame();
    let cached_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    // The closed tick received over the socket was cached too: the preview has 299 + 1 bars.
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS + 1);
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Connecting));
    assert_eq!(
        t.app.pane_forming(0),
        None,
        "cached preview has no forming bar before the refresh"
    );
    // Until the refresh lands the cached preview must never claim LIVE; once LIVE is reported
    // the early buffered ticks must already be present (230 -> 231, nothing lost).
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        t.frame();
        let state = t.app.pane_feed_state(0).cloned();
        let forming = t.app.pane_forming(0).map(|bar| bar.close());
        if state == Some(PaneFeedState::Live) {
            assert!(
                matches!(forming, Some(close) if (close - 230.0).abs() < 1e-9 || (close - 231.0).abs() < 1e-9),
                "early buffered forming ticks must be drained on Live, got {forming:?}"
            );
            assert_eq!(
                t.app.pane_bar_count(0),
                LIVE_INITIAL_HISTORY_BARS,
                "the refresh history replaced the cached preview"
            );
            break;
        }
        assert!(
            matches!(
                state,
                Some(PaneFeedState::Connecting | PaneFeedState::Reconnecting { .. })
            ),
            "cached preview state must stay CONNECTING until refreshed: {state:?}"
        );
        assert!(
            Instant::now() < deadline,
            "cached refresh never reached LIVE: state={state:?} forming={forming:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(4),
        "drained early forming tick 231",
        |t| t.app.pane_forming(0).map(|bar| bar.close()) == Some(231.0),
    );
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    let cached_mark = wait_mark(&mut t, &ws, "cached_tick");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(4),
        "cached-path forming tick 232",
        |t| t.app.pane_forming(0).map(|bar| bar.close()) == Some(232.0),
    );
    let cached_forming_ms = Instant::now().duration_since(cached_mark).as_secs_f64() * 1000.0;
    eprintln!(
        "live latency (mock, 100 ms refresh, debug test binary): cached_paint_ms={cached_paint_ms:.1} cached_ws_send_to_forming_ms={cached_forming_ms:.1}"
    );
    assert!(cached_paint_ms < 1_000.0);
    assert!(
        cached_forming_ms < 500.0,
        "live update budget 500 ms exceeded (cached path): {cached_forming_ms:.1} ms"
    );
}

#[test]
fn mock_cached_bars_stay_offline_on_refresh_failure_and_retry_recovers() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(20_000)]]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    t.app.set_pane_venue("BINANCE");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "initial load",
        |t| loaded_with(LIVE_INITIAL_HISTORY_BARS)(t) && is_live(t),
    );
    wait_cache_files(&mut t, &root, 1);

    // The venue goes down; a cached revisit keeps the cached bars visible as OFFLINE (never
    // LIVE) and exposes the header Retry action.
    server.fail_all.store(true, Ordering::SeqCst);
    t.app.set_pane_venue("DEMO");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore",
        loaded_with(8),
    );
    let requests_before = kline_requests(&server).len();
    t.app.set_pane_venue("BINANCE");
    t.frame();
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        t.frame();
        if matches!(t.app.pane_feed_state(0), Some(PaneFeedState::Offline(_))) {
            break;
        }
        assert_ne!(
            t.app.pane_feed_state(0),
            Some(&PaneFeedState::Live),
            "failing refresh must never show LIVE"
        );
        assert!(
            Instant::now() < deadline,
            "refresh failure never surfaced: {:?}",
            t.app.pane_feed_state(0)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&PaneLoadState::Loaded),
        "cached bars stay visible on refresh failure"
    );
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(t.app.feed_state(), FeedState::Offline);
    assert!(t.app.pane_feed_error(0).is_some());
    assert!(
        kline_requests(&server).len() > requests_before,
        "refresh was attempted"
    );
    let retry = t.ensure_node(ids::pane_feed_retry(0));
    assert_eq!(retry.name, "Retry");
    let text = t.semantics_text();
    assert!(text.contains("OFFLINE"), "{text}");
    eprintln!(
        "live cache offline evidence (mock): state={:?} load={:?} bars={} retry_present=true",
        t.app.pane_feed_state(0),
        t.app.pane_load_state(0),
        t.app.pane_bar_count(0)
    );

    // Venue recovers; Retry repaints cached bars and the refresh reaches LIVE.
    server.fail_all.store(false, Ordering::SeqCst);
    let requests_before_retry = kline_requests(&server).len();
    t.click_id(ids::pane_feed_retry(0));
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "retry recovery",
        |t| {
            t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
                && t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
                && is_live(t)
        },
    );
    assert!(kline_requests(&server).len() > requests_before_retry);
    let labels: Vec<&str> = t
        .app
        .pane_feed_transitions(0)
        .iter()
        .map(|state| state.label())
        .collect();
    assert!(labels.contains(&"OFFLINE"), "{labels:?}");
    assert!(labels.contains(&"LIVE"), "{labels:?}");
}

#[test]
fn mock_history_cache_survives_restart_and_expires_after_ttl() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let total_rows = 2500usize;
    let start = floor - (total_rows as i64 - 1) * MINUTE;
    let server = RangeHistoryServer::start(history_rows(start, total_rows), 0);
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(20_000)]]);

    // First run populates the persistent cache.
    let mut t = launch_mock(&root, provider(&server, &ws));
    t.app.set_pane_venue("BINANCE");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "first run",
        |t| loaded_with(LIVE_INITIAL_HISTORY_BARS)(t) && is_live(t),
    );
    wait_cache_files(&mut t, &root, 1);
    let files = cache_files(&root);
    let bytes = fs::metadata(root.workspace_dir().join(CACHE_DIR_NAME).join(&files[0]))
        .map(|meta| meta.len())
        .unwrap_or(0);
    eprintln!(
        "live cache files (mock): count={} bytes={bytes}",
        files.len()
    );
    assert!(bytes > 0);
    // Restore a demo pane in the saved workspace so the next app instance starts on DEMO and
    // the cache hit is observed on the venue-selection frame.
    t.app.set_pane_venue("DEMO");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore before restart",
        loaded_with(8),
    );
    drop(t);

    // Restart within the 24 h TTL: the disk cache paints in the selection frame.
    server.latency_ms.store(100, Ordering::SeqCst);
    let mut t = launch_mock(&root, provider(&server, &ws));
    let started = Instant::now();
    t.app.set_pane_venue("BINANCE");
    t.frame();
    let restart_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(t.app.pane_load_state(0), Some(&PaneLoadState::Loaded));
    assert_eq!(t.app.pane_bar_count(0), LIVE_INITIAL_HISTORY_BARS);
    assert_eq!(t.app.pane_feed_state(0), Some(&PaneFeedState::Connecting));
    assert!(restart_paint_ms < 1_000.0, "{restart_paint_ms:.1} ms");
    eprintln!("live cache restart (mock): cached_paint_ms={restart_paint_ms:.1}");
    // Restore a demo pane so the TTL run starts on DEMO rather than reopening the live pane at
    // App::open (before the first tick publishes the clock).
    t.app.set_pane_venue("DEMO");
    wait_ms(
        &mut t,
        Instant::now(),
        Duration::from_secs(8),
        "demo restore before ttl run",
        loaded_with(8),
    );
    drop(t);

    // Past the 24 h TTL the expired cache entry is ignored and the pane fetches normally.
    let mut t = launch_mock(&root, provider(&server, &ws));
    t.time_ms += HISTORY_CACHE_TTL_MS + 60_000;
    // The next frame publishes the advanced app clock (`App::tick`) before the request runs.
    t.frame();
    let started = Instant::now();
    t.app.set_pane_venue("BINANCE");
    t.frame();
    assert_eq!(
        t.app.pane_load_state(0),
        Some(&PaneLoadState::Loading),
        "expired cache entry is not painted"
    );
    assert_eq!(t.app.pane_bar_count(0), 0);
    let expired_paint_ms = wait_ms(
        &mut t,
        started,
        Duration::from_secs(8),
        "expired cache refetch",
        loaded_with(LIVE_INITIAL_HISTORY_BARS),
    );
    eprintln!("live cache ttl (mock): expired_cache_refetch_paint_ms={expired_paint_ms:.1}");
}

/// Waits for a condition while pumping frames; returns false on timeout.
fn try_wait(
    t: &mut TestApp,
    timeout: Duration,
    mut predicate: impl FnMut(&TestApp) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        t.frame();
        if predicate(t) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn venue_dropdown_index(code: &str) -> usize {
    match code {
        "BINANCE" => 1,
        "BYBIT" => 2,
        "OKX" => 3,
        "COINBASE" => 4,
        "KRAKEN" => 5,
        "HYPERLIQUID" => 6,
        "DERIBIT" => 7,
        other => panic!("unknown venue {other}"),
    }
}

/// Opt-in real-endpoint app-level latency probe for all seven public wave-1 venues.
///
/// Run with `OCHART_LIVE_SMOKE=1 cargo test -p ochart --test live_latency_flows
/// real_venues_first_paint_latency -- --ignored --nocapture`. Prints only counts, states and
/// timings - never prices, payloads or files.
#[test]
#[ignore = "contacts public venue endpoints; run with OCHART_LIVE_SMOKE=1 --ignored --nocapture"]
fn real_venues_first_paint_latency() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        eprintln!("OCHART_LIVE_SMOKE!=1; skipping real-venue latency probe");
        return;
    }
    const VENUES: [(&str, &str); 7] = [
        ("BINANCE", "BTCUSDT"),
        ("BYBIT", "BTCUSDT"),
        ("OKX", "BTC-USDT"),
        ("COINBASE", "BTC-USD"),
        ("KRAKEN", "XBTUSD"),
        ("HYPERLIQUID", "BTC"),
        ("DERIBIT", "BTC-PERPETUAL"),
    ];
    let root = TestRoot::new();
    let open_real = |root: &TestRoot| -> TestApp {
        let app = App::open(
            AppOptions::headless(root.path())
                .with_demo_bars(8)
                .with_live_feed_options(live_options()),
        )
        .expect("open app");
        let mut t = TestApp::from_app(app, 1440, 900, 1.0);
        t.wait_ready();
        t
    };
    let select_series = |t: &mut TestApp, code: &str, expected: &str| {
        t.app.set_pane_venue(code);
        t.frame();
        if t.app.pane_symbol(0) != Some(expected) {
            let _ = t.app.set_pane_symbol(expected);
            t.frame();
        }
    };

    // Run 1: uncached (fresh cache directory), sequential over all seven venues.
    let mut t = open_real(&root);
    let mut failures: Vec<String> = Vec::new();
    for (code, expected) in VENUES {
        let started = Instant::now();
        select_series(&mut t, code, expected);
        let symbol = t.app.pane_symbol(0).unwrap_or("?").to_owned();
        let painted = try_wait(&mut t, Duration::from_secs(20), |t| {
            t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded) && t.app.pane_bar_count(0) > 0
        });
        let first_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
        let bars = t.app.pane_bar_count(0);
        let forming = t.app.pane_forming(0).is_some();
        let reached_live = try_wait(&mut t, Duration::from_secs(8), |t| {
            is_live(t)
                || matches!(
                    t.app.pane_feed_state(0),
                    Some(PaneFeedState::Offline(_) | PaneFeedState::Error(_))
                )
        });
        let live_ms = started.elapsed().as_secs_f64() * 1000.0;
        let state = t
            .app
            .pane_feed_state(0)
            .map(|state| state.label())
            .unwrap_or("?");
        eprintln!(
            "live latency (real, app-level): phase=uncached venue={code} symbol={symbol} painted={painted} first_paint_ms={first_paint_ms:.1} bars={bars} forming={forming} reached_live={reached_live} live_ms={live_ms:.1} state={state} load={:?}",
            t.app.pane_load_state(0)
        );
        if !painted {
            failures.push(format!("{code}: uncached history did not paint"));
        } else if first_paint_ms >= 2_000.0 {
            failures.push(format!(
                "{code}: uncached first paint {first_paint_ms:.1} ms >= 2000 ms"
            ));
        }
    }
    // Wait for the cache writer to persist all seven histories, then restart the app.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        t.frame();
        if cache_files(&root).len() >= VENUES.len() {
            break;
        }
        if Instant::now() >= deadline {
            eprintln!(
                "live cache (real): only {} files written",
                cache_files(&root).len()
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!(
        "live cache (real): files={} bytes={}",
        cache_files(&root).len(),
        cache_files(&root)
            .iter()
            .filter_map(
                |name| fs::metadata(root.workspace_dir().join(CACHE_DIR_NAME).join(name)).ok()
            )
            .map(|meta| meta.len())
            .sum::<u64>()
    );
    // Leave the pane on DEMO so the next app instance starts on the demo feed and every venue is
    // selected explicitly in run 2.
    t.app.set_pane_venue("DEMO");
    let _ = try_wait(&mut t, Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded) && t.app.pane_bar_count(0) == 8
    });
    drop(t);

    // Run 2: restart on the same root; cached histories paint in the selection frame.
    let mut t = open_real(&root);
    for (code, expected) in VENUES {
        let index = venue_dropdown_index(code);
        let started = Instant::now();
        t.app.set_pane_venue(code);
        t.frame();
        if t.app.pane_symbol(0) != Some(expected) {
            let _ = t.app.set_pane_symbol(expected);
            t.frame();
        }
        let cached_paint_ms = started.elapsed().as_secs_f64() * 1000.0;
        let immediate = t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) > 0
            && t.app.pane_feed_state(0) == Some(&PaneFeedState::Connecting);
        let bars = t.app.pane_bar_count(0);
        let reached_live = try_wait(&mut t, Duration::from_secs(8), |t| {
            is_live(t)
                || matches!(
                    t.app.pane_feed_state(0),
                    Some(PaneFeedState::Offline(_) | PaneFeedState::Error(_))
                )
        });
        let live_ms = started.elapsed().as_secs_f64() * 1000.0;
        let state = t
            .app
            .pane_feed_state(0)
            .map(|state| state.label())
            .unwrap_or("?");
        eprintln!(
            "live latency (real, app-level): phase=cached venue={code} (menu {index}) immediate_cached_paint={immediate} cached_paint_ms={cached_paint_ms:.1} bars={bars} reached_live={reached_live} live_ms={live_ms:.1} state={state}"
        );
        if !immediate {
            failures.push(format!("{code}: cached restart paint was not immediate"));
        } else if cached_paint_ms >= 1_000.0 {
            failures.push(format!(
                "{code}: cached first paint {cached_paint_ms:.1} ms >= 1000 ms"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "real venue latency budget failures: {failures:?}"
    );
}

// ----- issue #71: coalescing, in-place closed updates, streaming + panning -----------------

fn wait_live_pane(t: &mut TestApp) {
    t.app.set_pane_venue("BINANCE");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS
            && t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "live pane never became ready: load={:?} bars={} state={:?}",
            t.app.pane_load_state(0),
            t.app.pane_bar_count(0),
            t.app.pane_feed_state(0)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn add_study_and_wait(t: &mut TestApp, id: &str) {
    assert!(t.app.run_command(&study_add_command(id)), "add study {id}");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        t.frame();
        let studies = t.app.pane_studies(0);
        if studies.len() == 1 && studies[0].status == StudyStatus::Ready {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "study {id} never became ready: {:?}",
            studies
                .iter()
                .map(|study| study.status.clone())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait_study_ready_with_bars(t: &mut TestApp, bars: usize) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        t.frame();
        let studies = t.app.pane_studies(0);
        if !studies.is_empty()
            && studies
                .iter()
                .all(|study| study.status == StudyStatus::Ready)
            && studies[0]
                .plots
                .first()
                .is_some_and(|plot| plot.values().len() == bars)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "study never became ready for {bars} bars: {:?} plots={:?}",
            studies
                .iter()
                .map(|study| study.status.clone())
                .collect::<Vec<_>>(),
            studies.first().map(|study| study
                .plots
                .iter()
                .map(|plot| plot.values().len())
                .collect::<Vec<_>>())
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn assert_sma_matches_batch(t: &TestApp, bars: usize) {
    let study = &t.app.pane_studies(0)[0];
    assert_eq!(study.status, StudyStatus::Ready);
    let closed: Vec<ClosedBar> = t.app.pane_chart(0).expect("chart").panes[0]
        .series
        .bars
        .clone();
    assert_eq!(closed.len(), bars);
    let catalog = BuiltinCatalog::new().expect("catalog");
    let expected = catalog
        .get("sma")
        .expect("sma")
        .compute(&closed, &study.settings)
        .expect("batch compute");
    let actual = study.plots[0].values();
    let expected_values = expected.plots()[0].values();
    assert_eq!(actual.len(), expected_values.len());
    assert_eq!(actual.len(), bars);
    for (index, (a, e)) in actual.iter().zip(expected_values.iter()).enumerate() {
        if e.is_nan() {
            assert!(a.is_nan(), "index {index}: expected NaN, got {a}");
        } else {
            let tolerance = 1e-9 * e.abs().max(1.0);
            assert!(
                (a - e).abs() <= tolerance,
                "index {index}: incremental {a} != batch {e}"
            );
        }
    }
}

#[test]
fn mock_rapid_updates_in_one_frame_coalesce_to_one_commit_and_one_study_submit() {
    const CLOSED: usize = 8;
    const FORMING: usize = 12;
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let mut script = vec![WsStep::Sleep(1500)];
    for k in 0..CLOSED {
        let close = 400.0 + k as f64 * 0.5;
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            next_bar + k as i64 * MINUTE,
            close - 0.5,
            close + 0.5,
            close - 1.0,
            close,
            10.0 + k as f64,
            true,
        )));
    }
    let forming_time = next_bar + CLOSED as i64 * MINUTE;
    for j in 0..FORMING {
        let close = 420.0 + j as f64 * 0.25;
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            419.0,
            close + 0.5,
            418.0,
            close,
            20.0 + j as f64,
            false,
        )));
    }
    script.push(WsStep::Sleep(20_000));
    let server = RangeHistoryServer::start(rows, 0);
    let ws = MockWsServer::start(vec![script]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);
    add_study_and_wait(&mut t, "sma");
    t.frame();
    let queued_before = t.app.queued_live_updates();
    let stats_before = t.app.live_update_stats();
    let _ = t.app.take_live_latency_samples();

    // Wait until all 20 WebSocket messages are queued by the socket worker without pumping a
    // frame, so the next App::frame drains and applies the whole burst in one batch.
    let deadline = Instant::now() + Duration::from_secs(10);
    while t.app.queued_live_updates() < queued_before + (CLOSED + FORMING) as u64 {
        assert!(
            Instant::now() < deadline,
            "burst was never queued: queued={} expected={}",
            t.app.queued_live_updates(),
            queued_before + (CLOSED + FORMING) as u64
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    // One frame applies every update: sequential closed bars + the latest forming bar once.
    t.frame();
    let stats = t.app.live_update_stats();
    assert_eq!(
        stats.batches - stats_before.batches,
        1,
        "one coalesced batch"
    );
    assert_eq!(
        stats.updates - stats_before.updates,
        (CLOSED + FORMING) as u64
    );
    assert_eq!(stats.closed_bars - stats_before.closed_bars, CLOSED as u64);
    assert_eq!(
        stats.chart_commits - stats_before.chart_commits,
        1,
        "one chart series commit + scale refresh"
    );
    assert_eq!(
        stats.forming_commits - stats_before.forming_commits,
        1,
        "latest forming bar committed once"
    );
    assert_eq!(
        stats.study_submits - stats_before.study_submits,
        1,
        "studies submitted at most once for the frame"
    );
    let final_forming_close = 420.0 + (FORMING - 1) as f64 * 0.25;
    assert_eq!(
        t.app.pane_bar_count(0),
        LIVE_INITIAL_HISTORY_BARS + CLOSED,
        "all closed bars appended exactly once"
    );
    assert_eq!(
        t.app.pane_forming(0).map(|bar| bar.close()),
        Some(final_forming_close)
    );
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    assert_eq!(series.bars.len(), LIVE_INITIAL_HISTORY_BARS + CLOSED);
    assert_eq!(series.bars.last().map(|bar| bar.close()), Some(403.5));
    assert_eq!(
        series.forming.map(|bar| bar.close()),
        Some(final_forming_close)
    );
    let times: Vec<i64> = series.bars.iter().map(|bar| bar.time()).collect();
    assert!(
        times.windows(2).all(|pair| pair[0] < pair[1]),
        "ascending, unique"
    );
    // The frame's display list already carries the latest forming price tag.
    let price_text = format!("{final_forming_close:.2}");
    assert_eq!(price_text, "422.75");
    let out = t.last.as_ref().expect("frame output");
    assert!(
        out.display_list.items.iter().any(|item| {
            matches!(item, DisplayItem::Text { text, .. } if text.contains(&price_text))
        }),
        "updates applied in the frame are in its display list"
    );
    // Receipt -> state latency for the coalesced batch: every message recorded one sample
    // with the same apply instant, and the batch was applied well inside the 50 ms goal.
    let samples = t.app.take_live_latency_samples();
    assert_eq!(samples.len(), CLOSED + FORMING);
    let applied_at = samples[0].applied_at;
    assert!(samples.iter().all(|sample| sample.applied_at == applied_at));
    assert!(
        samples
            .iter()
            .all(|sample| sample.received_at <= sample.applied_at)
    );
    assert!(samples.iter().all(|sample| sample.updates == 1));
    assert!(samples.iter().all(|sample| sample.closed_bars == CLOSED));
    assert!(
        samples
            .iter()
            .all(|sample| sample.latest_price == Some(final_forming_close))
    );
    let earliest_receipt = samples
        .iter()
        .map(|sample| sample.received_at)
        .min()
        .expect("earliest receipt");
    let processing_ms = applied_at.duration_since(earliest_receipt).as_secs_f64() * 1000.0;
    eprintln!(
        "live coalescing (mock, debug test binary): updates={} batches=1 closed={CLOSED} forming={FORMING} receipt_to_state_ms={processing_ms:.3}",
        CLOSED + FORMING
    );
    assert!(
        processing_ms < 50.0,
        "receipt -> state budget 50 ms exceeded for a 20-update coalesced batch: {processing_ms:.3} ms"
    );
    // Studies recompute once from the final history; the incremental append equals batch.
    wait_study_ready_with_bars(&mut t, LIVE_INITIAL_HISTORY_BARS + CLOSED);
    assert_eq!(t.app.last_study_incremental(0), Some(true));
    assert_sma_matches_batch(&t, LIVE_INITIAL_HISTORY_BARS + CLOSED);
    // Live updates stay on the WebSocket: no REST polling while streaming.
    let rest_requests = kline_requests(&server).len();
    assert_eq!(
        rest_requests, 1,
        "only the initial history REST request ran"
    );
    for _ in 0..20 {
        t.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        kline_requests(&server).len(),
        rest_requests,
        "no REST polling after the initial history load"
    );
}

#[test]
fn mock_closed_bar_appends_in_place_and_studies_stay_incremental() {
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let forming_time = next_bar + MINUTE;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let ws = MockWsServer::start(vec![vec![
        WsStep::Sleep(1200),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT", "1m", next_bar, 398.0, 400.5, 397.5, 400.0, 25.0, true,
        )),
        WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            forming_time,
            400.0,
            402.0,
            399.5,
            401.25,
            3.0,
            false,
        )),
        WsStep::Sleep(20_000),
    ]]);
    let server = RangeHistoryServer::start(rows, 0);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);
    add_study_and_wait(&mut t, "sma");
    t.frame();
    let stats_before = t.app.live_update_stats();
    let (buffer, capacity) = {
        let series = &t.app.pane_chart(0).expect("chart").panes[0].series;
        (series.bars.as_ptr(), series.bars.capacity())
    };
    assert!(
        capacity > LIVE_INITIAL_HISTORY_BARS,
        "history series keeps headroom for in-place appends: capacity={capacity}"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if t.app.pane_bar_count(0) == LIVE_INITIAL_HISTORY_BARS + 1
            && t.app.pane_forming(0).map(|bar| bar.close()) == Some(401.25)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "closed + forming update never applied: bars={} forming={:?}",
            t.app.pane_bar_count(0),
            t.app.pane_forming(0).map(|bar| bar.close())
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let chart = t.app.pane_chart(0).expect("chart");
    let series = &chart.panes[0].series;
    assert_eq!(series.bars.len(), LIVE_INITIAL_HISTORY_BARS + 1);
    assert_eq!(
        series.bars.as_ptr(),
        buffer,
        "closed bar was appended into the existing history buffer (no series rebuild/clone)"
    );
    assert_eq!(series.bars.last().map(|bar| bar.close()), Some(400.0));
    assert_eq!(series.forming, t.app.pane_forming(0).copied());
    assert_eq!(series.forming.map(|bar| bar.time()), Some(forming_time));
    let stats = t.app.live_update_stats();
    assert_eq!(stats.closed_bars - stats_before.closed_bars, 1);
    assert!(stats.updates - stats_before.updates >= 2);
    assert_eq!(
        stats.study_submits - stats_before.study_submits,
        1,
        "studies submitted once for the closed bar (forming-only updates never resubmit)"
    );
    assert_eq!(
        stats.chart_commits - stats_before.chart_commits,
        stats.batches - stats_before.batches,
        "every changed batch commits the chart once"
    );
    wait_study_ready_with_bars(&mut t, LIVE_INITIAL_HISTORY_BARS + 1);
    assert_eq!(t.app.last_study_incremental(0), Some(true));
    assert_sma_matches_batch(&t, LIVE_INITIAL_HISTORY_BARS + 1);
}

#[test]
fn mock_streaming_pan_drags_stay_bounded_without_study_job_storm() {
    const MINUTES: usize = 6;
    const TICKS_PER_MINUTE: usize = 5;
    let root = TestRoot::new();
    let floor = floor_minute(START_TIME_MS);
    let start = floor - LIVE_INITIAL_HISTORY_BARS as i64 * MINUTE;
    let next_bar = floor;
    let rows = history_rows(start, LIVE_INITIAL_HISTORY_BARS);
    let mut script = vec![WsStep::Sleep(1200)];
    let mut sequence = 0usize;
    for minute in 0..MINUTES {
        let bar_time = next_bar + minute as i64 * MINUTE;
        let mut close = 300.0;
        for _ in 0..TICKS_PER_MINUTE {
            sequence += 1;
            close = 300.0 + sequence as f64 * 0.25;
            script.push(WsStep::Text(binance_ws_kline(
                "BTCUSDT",
                "1m",
                bar_time,
                299.0,
                close + 0.5,
                298.0,
                close,
                5.0,
                false,
            )));
            script.push(WsStep::Sleep(4));
        }
        script.push(WsStep::Text(binance_ws_kline(
            "BTCUSDT",
            "1m",
            bar_time,
            299.0,
            close + 0.5,
            298.0,
            close,
            9.0,
            true,
        )));
    }
    let final_time = next_bar + MINUTES as i64 * MINUTE;
    script.push(WsStep::Text(binance_ws_kline(
        "BTCUSDT", "1m", final_time, 299.0, 310.0, 298.0, 305.0, 2.0, false,
    )));
    script.push(WsStep::Sleep(20_000));
    let server = RangeHistoryServer::start(rows, 0);
    let ws = MockWsServer::start(vec![script]);
    let mut t = launch_mock(&root, provider(&server, &ws));
    wait_live_pane(&mut t);
    add_study_and_wait(&mut t, "sma");
    t.frame();
    let stats_before = t.app.live_update_stats();
    let (cx, cy) = t
        .app
        .pane_chart_rect(0)
        .map(|rect| (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5))
        .unwrap_or((720.0, 450.0));
    let offset_before = t.app.pane_chart(0).expect("chart").panes[0]
        .time_scale
        .right_offset;
    let mut panned = false;
    let mut frames = 0usize;
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let dx = if (frames / 6).is_multiple_of(2) {
            8.0
        } else {
            -8.0
        };
        t.events.push(InputEvent::MouseMove { x: cx, y: cy });
        t.events.push(InputEvent::MouseDown {
            button: MouseButton::Left,
            x: cx,
            y: cy,
            modifiers: Modifiers::NONE,
        });
        t.events.push(InputEvent::MouseMove { x: cx + dx, y: cy });
        t.events.push(InputEvent::MouseUp {
            button: MouseButton::Left,
            x: cx + dx,
            y: cy,
            modifiers: Modifiers::NONE,
        });
        t.frame();
        frames += 1;
        if t.app.pane_chart(0).expect("chart").panes[0]
            .time_scale
            .right_offset
            != offset_before
        {
            panned = true;
        }
        let bars = t.app.pane_bar_count(0);
        let forming = t.app.pane_forming(0).map(|bar| bar.close());
        if bars == LIVE_INITIAL_HISTORY_BARS + MINUTES && forming == Some(305.0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stream never completed while panning: bars={bars} forming={forming:?} frames={frames}"
        );
    }
    assert!(panned, "repeated pan drags moved the time scale");
    wait_study_ready_with_bars(&mut t, LIVE_INITIAL_HISTORY_BARS + MINUTES);
    let stats = t.app.live_update_stats();
    let updates = stats.updates - stats_before.updates;
    let batches = stats.batches - stats_before.batches;
    let closed = stats.closed_bars - stats_before.closed_bars;
    let chart_commits = stats.chart_commits - stats_before.chart_commits;
    let study_submits = stats.study_submits - stats_before.study_submits;
    assert_eq!(
        updates,
        (MINUTES * TICKS_PER_MINUTE + MINUTES + 1) as u64,
        "every streamed update applied exactly once"
    );
    assert_eq!(closed, MINUTES as u64);
    assert_eq!(
        chart_commits, batches,
        "one chart commit per coalesced batch"
    );
    assert!(
        study_submits >= 1 && study_submits <= MINUTES as u64,
        "at most one study submission per closed bar (no study job storm): {study_submits} submits for {closed} closed bars over {frames} frames"
    );
    assert_sma_matches_batch(&t, LIVE_INITIAL_HISTORY_BARS + MINUTES);
    eprintln!(
        "live streaming pan (mock, debug test binary): frames={frames} updates={updates} batches={batches} closed={closed} study_submits={study_submits}"
    );
}
