//! Tick-timeframe acceptance tests against local mock HTTP + WebSocket servers: per-venue trade
//! history backfill, N-trade bar building, history-start marker, older-page alignment, reconnect
//! trade-gap refill, cached reload, custom bar size dialog, disabled options for sources without
//! trade feeds and honest stream-only behaviour.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::mocks::{DynamicHttpServer, MockWsServer, RecordingNotifier, WsStep};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::ids;
use ochart::live_feed::{AdapterProvider, LiveFeedOptions};
use ochart::state::{AppOptions, PaneFeedState, PaneLoadState};
use ochart_adapters::{
    BinanceAdapter, CanonicalSymbol, HyperliquidAdapter, LiveSubscription, VenueAdapter,
    VenueDescriptor,
};
use ochart_core::{BarUpdate, SeriesKey, Time, Timeframe, Trade};
use ochart_net::{CancelToken, HttpClient, HttpRequest};
use ochart_platform::Key;
use ochart_sdk::AdapterError;
use ochart_ui::StateFlags;

const BASE: i64 = START_TIME_MS - 3_600_000;

fn binance_trade(id: u64, time: i64, maker: bool) -> String {
    let price = 100.0 + id as f64 * 0.5;
    format!(
        r#"{{"e":"trade","E":{time},"s":"BTCUSDT","t":{id},"p":"{price:.2}","q":"1.00","T":{time},"m":{maker},"M":true}}"#
    )
}

fn binance_trade_time(id: u64) -> i64 {
    BASE + (id as i64 - 1) * 1_000
}

fn binance_trades_json(ids: impl Iterator<Item = u64>) -> String {
    let rows: Vec<String> = ids
        .map(|id| {
            let time = binance_trade_time(id);
            format!(
                r#"{{"a":{id},"p":"{:.2}","q":"1.00","f":{id},"l":{id},"T":{time},"m":{}}}"#,
                100.0 + id as f64 * 0.5,
                id % 2 == 0
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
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

/// Test wrapper around a real venue adapter whose candle socket is disabled so switching a
/// demo pane to a live venue does not consume a mock WebSocket script before the tick feed
/// starts.
struct TickOnlySocketAdapter {
    inner: Arc<dyn VenueAdapter>,
}

impl VenueAdapter for TickOnlySocketAdapter {
    fn descriptor(&self) -> &VenueDescriptor {
        self.inner.descriptor()
    }
    fn default_symbols(&self) -> Vec<CanonicalSymbol> {
        self.inner.default_symbols()
    }
    fn canonical_symbol(&self, input: &str) -> Option<CanonicalSymbol> {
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
    fn live_subscription(&self, _series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        Err(AdapterError::new("mock: candle socket disabled"))
    }
    fn handle_ws_message(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<BarUpdate>, AdapterError> {
        self.inner.handle_ws_message(series, message)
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
    fn trade_subscription(&self, series: &SeriesKey) -> Result<LiveSubscription, AdapterError> {
        self.inner.trade_subscription(series)
    }
    fn parse_ws_trades(
        &self,
        series: &SeriesKey,
        message: &str,
    ) -> Result<Vec<Trade>, AdapterError> {
        self.inner.parse_ws_trades(series, message)
    }
    fn trade_history_request(
        &self,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
    ) -> Result<HttpRequest, AdapterError> {
        self.inner.trade_history_request(series, limit, end_time)
    }
    fn parse_trade_history(
        &self,
        series: &SeriesKey,
        body: &[u8],
    ) -> Result<Vec<Trade>, AdapterError> {
        self.inner.parse_trade_history(series, body)
    }
    fn fetch_trade_history(
        &self,
        client: &HttpClient,
        series: &SeriesKey,
        limit: usize,
        end_time: Option<Time>,
        cancel: &CancelToken,
    ) -> Result<Vec<Trade>, AdapterError> {
        self.inner
            .fetch_trade_history(client, series, limit, end_time, cancel)
    }
}

struct TickProvider {
    rest: String,
    ws: String,
    hyper_rest: Option<String>,
    hyper_ws: Option<String>,
}

impl AdapterProvider for TickProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        match venue.trim().to_ascii_uppercase().as_str() {
            "BINANCE" => BinanceAdapter::with_endpoints(&self.rest, &self.ws)
                .ok()
                .map(|inner| {
                    Arc::new(TickOnlySocketAdapter {
                        inner: Arc::new(inner),
                    }) as Arc<dyn VenueAdapter>
                }),
            "HYPERLIQUID" => {
                let rest = self.hyper_rest.as_deref()?;
                let ws = self.hyper_ws.as_deref()?;
                HyperliquidAdapter::with_endpoints(rest, ws)
                    .ok()
                    .map(|inner| {
                        Arc::new(TickOnlySocketAdapter {
                            inner: Arc::new(inner),
                        }) as Arc<dyn VenueAdapter>
                    })
            }
            _ => None,
        }
    }
}

fn tick_provider(history: &DynamicHttpServer, ws: &MockWsServer) -> TickProvider {
    TickProvider {
        rest: history.base_url.clone(),
        ws: ws.url.clone(),
        hyper_rest: None,
        hyper_ws: None,
    }
}

fn launch(root: &TestRoot, provider: TickProvider) -> TestApp {
    let notifier = RecordingNotifier::new();
    let options = AppOptions::headless(root.path())
        .with_demo_bars(120)
        .with_adapter_provider(Arc::new(provider))
        .with_live_feed_options(live_options())
        .with_notifier(Box::new(notifier));
    let app = App::open(options).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn wait_for(
    t: &mut TestApp,
    timeout: Duration,
    what: &str,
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
                "tick condition not met: {what}; feed={:?} load={:?} bars={} forming={:?} forming_trades={} start={:?} note={:?} error={:?} exhausted={}",
                t.app.pane_feed_state(0),
                t.app.pane_load_state(0),
                t.app.pane_bar_count(0),
                t.app.pane_forming(0).map(|bar| bar.time()),
                t.app.pane_tick_forming_trades(0),
                t.app.pane_tick_history_start_ms(0),
                t.app.pane_tick_history_note(0),
                t.app.pane_feed_error(0),
                t.app.pane_history_exhausted(0),
            );
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn bar_times(t: &TestApp) -> Vec<i64> {
    t.app.pane_chart(0).expect("chart").panes[0]
        .series
        .bars
        .iter()
        .map(|bar| bar.time())
        .collect()
}

#[test]
fn tick_pane_backfills_builds_bars_reconnect_gap_older_paging_and_cached_reload() {
    let calls = Arc::new(AtomicUsize::new(0));
    let call_counter = Arc::clone(&calls);
    let server = DynamicHttpServer::start(move |path| {
        if path.starts_with("/api/v3/aggTrades") {
            if let Some(end_time) = path
                .split("endTime=")
                .nth(1)
                .and_then(|rest| rest.split('&').next())
                .and_then(|value| value.parse::<i64>().ok())
            {
                // Older history: ids 1..=15 strictly older than the initial snapshot.
                std::thread::sleep(Duration::from_millis(80));
                let rows: Vec<String> = (1u64..=15)
                    .filter(|id| binance_trade_time(*id) <= end_time)
                    .map(|id| {
                        let time = binance_trade_time(id);
                        format!(
                            r#"{{"a":{id},"p":"{:.2}","q":"1.00","f":{id},"l":{id},"T":{time},"m":{}}}"#,
                            100.0 + id as f64 * 0.5,
                            id % 2 == 0
                        )
                    })
                    .collect();
                return (200, Vec::new(), format!("[{}]", rows.join(",")));
            }
            // Initial history request and the initial-open gap overlap both see ids 16..=40;
            // requests after that (the reconnect trade-gap refetch) see ids 16..=55 including
            // the trades missed while disconnected.
            let index = call_counter.fetch_add(1, Ordering::SeqCst);
            let last = if index < 2 { 40 } else { 55 };
            return (200, Vec::new(), binance_trades_json(16..=last));
        }
        if path.starts_with("/api/v3/klines") {
            return (200, Vec::new(), String::from("[]"));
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
        (404, Vec::new(), String::from("{}"))
    });
    // Connection 1: live trades 41..=46 (closes the forming bar, then opens a new forming bar),
    // then an abrupt disconnect. Connection 2: id 56 after the reconnect gap refetch lands.
    let mut script0: Vec<WsStep> = vec![WsStep::Sleep(20)];
    for id in 41u64..=45 {
        script0.push(WsStep::Text(binance_trade(
            id,
            binance_trade_time(id),
            id % 2 == 0,
        )));
        script0.push(WsStep::Sleep(8));
    }
    script0.push(WsStep::Text(binance_trade(
        46,
        binance_trade_time(46),
        false,
    )));
    script0.push(WsStep::Sleep(350));
    script0.push(WsStep::CloseAbrupt);
    let script1 = vec![
        WsStep::Sleep(120),
        WsStep::Text(binance_trade(56, binance_trade_time(56), false)),
        WsStep::Sleep(2000),
    ];
    let ws = MockWsServer::start(vec![script0, script1]);
    let root = TestRoot::new();
    let mut t = launch(&root, tick_provider(&server, &ws));

    // Demo panes have no trade feed: tick dropdown entries are disabled and visibly so.
    t.click_id(ids::top_timeframe());
    t.frame();
    for index in 8..=12 {
        let node = t.ensure_node(ids::top_timeframe().child(&format!("option#{}", index)));
        assert!(
            node.state.contains(StateFlags::DISABLED),
            "demo option {index} should be disabled"
        );
    }
    t.key(Key::Escape);
    t.frame();
    // Direct demo tick request is refused with a toast and leaves the timeframe unchanged.
    t.app.set_active_pane_timeframe(Timeframe::Ticks(10));
    t.frame();
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M1));
    assert!(
        t.semantics_text()
            .contains("Tick bars need a live venue trade feed"),
        "{}",
        t.semantics_text()
    );

    // Switch the active pane to BINANCE and select the 10T preset from the dropdown.
    t.choose_dropdown(ids::top_venue(), 1);
    t.frame();
    t.choose_dropdown(ids::top_timeframe(), 9);
    t.frame();
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Ticks(10)));

    // Initial trade backfill: 25 trades -> bars at trades 16 and 26, forming bar with 5 trades
    // starting at trade 36. The history-start marker sits at the oldest loaded trade (trade 16).
    wait_for(
        &mut t,
        Duration::from_secs(20),
        "initial tick snapshot",
        |t| {
            t.app.pane_tick_history_start_ms(0) == Some(binance_trade_time(16))
                && t.app.pane_bar_count(0) >= 2
                && t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
        },
    );
    let marker = t.app.pane_history_start(0).expect("history-start marker");
    assert_eq!(marker.time, binance_trade_time(16));
    assert_eq!(marker.label, "History begins");
    assert!(
        marker
            .detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with("Tick history starts ")),
        "{:?}",
        marker.detail
    );
    assert_eq!(t.app.pane_countdown_ms(0), None, "tick countdown hidden");
    assert_eq!(t.app.countdown_for_pane(0), None);
    assert!(
        t.semantics_text().contains("Tick "),
        "pane header shows tick forming caption: {}",
        t.semantics_text()
    );

    // Live trades 41..=45 close the forming bar 36..=45; trade 46 opens a fresh forming bar.
    wait_for(&mut t, Duration::from_secs(20), "live bar close", |t| {
        t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
            && t.app.pane_forming(0).map(|bar| bar.time()) == Some(binance_trade_time(46))
            && t.app.pane_tick_forming_trades(0) == 1
    });
    let times = bar_times(&t);
    assert!(times.contains(&binance_trade_time(16)), "{times:?}");
    assert!(times.contains(&binance_trade_time(26)), "{times:?}");
    assert!(times.contains(&binance_trade_time(36)), "{times:?}");

    // Reconnect: the trade-history gap refetch returns ids 16..=55. Duplicates 41..=46 are
    // skipped; the missed trades 47..=55 close the forming bar 46..=55; live trade 56 opens
    // the next forming bar and the retry error clears.
    wait_for(
        &mut t,
        Duration::from_secs(20),
        "reconnect gap refill",
        |t| {
            t.app.pane_forming(0).map(|bar| bar.time()) == Some(binance_trade_time(56))
                && t.app.pane_tick_forming_trades(0) == 1
                && t.app.pane_feed_error(0).is_none()
        },
    );
    let times = bar_times(&t);
    assert!(times.contains(&binance_trade_time(46)), "{times:?}");

    // Older trade-history paging (TimeRange venue, endTime cursor): ids 1..=15 align to one
    // complete 10-trade bar at trade 6 (trade 1..=5 dropped leading); the next short page
    // exhausts older history honestly.
    wait_for(&mut t, Duration::from_secs(20), "older tick page", |t| {
        t.app.pane_tick_history_start_ms(0) == Some(binance_trade_time(6))
    });
    let times = bar_times(&t);
    assert_eq!(
        times,
        vec![
            binance_trade_time(6),
            binance_trade_time(16),
            binance_trade_time(26),
            binance_trade_time(36),
            binance_trade_time(46),
        ],
        "{times:?}"
    );
    assert_eq!(
        t.app.pane_forming(0).map(|bar| bar.time()),
        Some(binance_trade_time(56))
    );
    assert_eq!(
        t.app.pane_history_start(0).map(|marker| marker.time),
        Some(binance_trade_time(6))
    );
    wait_for(
        &mut t,
        Duration::from_secs(15),
        "older history exhausted",
        |t| {
            t.app.pane_history_exhausted(0)
                && t.app
                    .pane_tick_history_note(0)
                    .is_some_and(|note| note.contains("paged back"))
        },
    );
    let paths = server.paths();
    let older_requests: Vec<&String> = paths
        .iter()
        .filter(|path| path.starts_with("/api/v3/aggTrades") && path.contains("endTime="))
        .collect();
    assert!(
        older_requests
            .iter()
            .any(|path| path.contains(&format!("endTime={}", binance_trade_time(16) - 1))),
        "{paths:?}"
    );
    // The first older page returned fewer trades than requested (15 < 1000), so the venue has
    // no further older trades: pagination stops instead of asking again.
    assert_eq!(older_requests.len(), 1, "{paths:?}");

    // Persist the workspace and history cache, then reopen: the cached tick bars paint at once
    // while the refresh is in flight (CONNECTING), then the fresh snapshot replaces them.
    let _ = t.app.save_snapshot();
    t.wait_saved();
    drop(t);

    let slow_server = DynamicHttpServer::start(|path| {
        if path.starts_with("/api/v3/aggTrades") {
            std::thread::sleep(Duration::from_millis(800));
            return (200, Vec::new(), binance_trades_json(16..=40));
        }
        if path.starts_with("/api/v3/exchangeInfo") {
            return (200, Vec::new(), String::from(r#"{"symbols":[]}"#));
        }
        (200, Vec::new(), String::from("{}"))
    });
    let slow_ws = MockWsServer::start(vec![vec![WsStep::Sleep(2000)]]);
    let options = AppOptions::headless(root.path())
        .with_demo_bars(120)
        .with_adapter_provider(Arc::new(tick_provider(&slow_server, &slow_ws)))
        .with_live_feed_options(live_options())
        .with_notifier(Box::new(RecordingNotifier::new()));
    let app = App::open(options).expect("reopen app");
    let mut t2 = TestApp::from_app(app, 1440, 900, 1.0);
    t2.frame();
    assert_eq!(t2.app.pane_timeframe(0), Some(Timeframe::Ticks(10)));
    assert_eq!(t2.app.pane_venue(0), Some("BINANCE"));
    assert!(
        t2.app.pane_bar_count(0) >= 4,
        "cached tick bars painted before refresh: {}",
        t2.app.pane_bar_count(0)
    );
    assert_eq!(
        t2.app.pane_tick_history_start_ms(0),
        Some(binance_trade_time(6))
    );
    assert!(
        t2.app
            .pane_tick_history_note(0)
            .is_some_and(|note| note.contains("cached tick bars")),
        "{:?}",
        t2.app.pane_tick_history_note(0)
    );
    wait_for(
        &mut t2,
        Duration::from_secs(15),
        "cached pane refresh",
        |t| {
            t.app.pane_bar_count(0) == 2
                && t.app.pane_tick_history_start_ms(0) == Some(binance_trade_time(16))
                && t.app.pane_tick_forming_trades(0) == 5
        },
    );
}

#[test]
fn custom_tick_dialog_validates_and_applies_and_venue_switch_falls_back() {
    let server = DynamicHttpServer::start(|path| {
        if path.starts_with("/api/v3/aggTrades") {
            return (200, Vec::new(), binance_trades_json(16..=40));
        }
        if path.starts_with("/api/v3/klines") || path.starts_with("/api/v3/exchangeInfo") {
            return (200, Vec::new(), String::from("{}"));
        }
        (200, Vec::new(), String::from("{}"))
    });
    let ws = MockWsServer::start(vec![vec![WsStep::Sleep(2500)]]);
    let root = TestRoot::new();
    let mut t = launch(&root, tick_provider(&server, &ws));
    t.choose_dropdown(ids::top_venue(), 1);
    t.frame();
    t.choose_dropdown(ids::top_timeframe(), 9);
    t.frame();
    wait_for(&mut t, Duration::from_secs(20), "10T live snapshot", |t| {
        t.app.pane_tick_history_start_ms(0) == Some(binance_trade_time(16))
            && t.app.pane_tick_forming_trades(0) == 5
            && t.app.pane_feed_state(0) == Some(&PaneFeedState::Live)
    });

    // Tick entries (1T=8, 10T=9, 100T=10, 1000T=11, Custom...=12) enabled for the live pane.
    t.click_id(ids::top_timeframe());
    t.frame();
    let option9 = t.ensure_node(ids::top_timeframe().child("option#9"));
    assert!(!option9.state.contains(StateFlags::DISABLED));
    let custom = t.ensure_node(ids::top_timeframe().child("option#12"));
    assert!(!custom.state.contains(StateFlags::DISABLED));
    // Choose Custom... to open the custom tick bar size dialog.
    t.click_id(ids::top_timeframe().child("option#12"));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Custom tick bar size"), "{text}");
    assert_eq!(t.app.tick_count_dialog_draft(), "10");
    assert!(t.node(ids::tick_count_input()).is_some());

    // Invalid size keeps the dialog open with an explicit error.
    t.set_text_input(ids::tick_count_input(), "0");
    t.frame();
    t.click_id(ids::tick_count_apply());
    t.frame();
    assert!(t.node(ids::dlg_tick_count()).is_some());
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Ticks(10)));
    assert!(
        t.app
            .tick_count_dialog_error()
            .is_some_and(|error| error.contains("1 to 1,000,000")),
        "{:?}",
        t.app.tick_count_dialog_error()
    );
    assert!(t.semantics_text().contains("1 to 1,000,000"));

    // Valid custom count 7T builds 7-trade bars from the 25-trade backfill: 3 closed bars and a
    // 4-trade forming bar (trades 22..=25 -> trade 22 starts the forming bar).
    t.set_text_input(ids::tick_count_input(), "7");
    t.frame();
    t.click_id(ids::tick_count_apply());
    t.frame();
    assert!(t.node(ids::dlg_tick_count()).is_none());
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Ticks(7)));
    wait_for(&mut t, Duration::from_secs(20), "custom 7T snapshot", |t| {
        t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
            && t.app.pane_tick_forming_trades(0) == 4
    });
    let times = bar_times(&t);
    assert_eq!(
        times,
        vec![
            binance_trade_time(16),
            binance_trade_time(23),
            binance_trade_time(30)
        ],
        "{times:?}"
    );
    assert_eq!(
        t.app.pane_forming(0).map(|bar| bar.time()),
        Some(binance_trade_time(37))
    );

    // Switching to the demo source from a tick pane falls back to 1m.
    t.choose_dropdown(ids::top_venue(), 0);
    t.frame();
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("DEMO"));
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M1));
}

#[test]
fn stream_only_venue_builds_live_tick_bars_and_reports_unrecoverable_gaps() {
    let hyper_http = DynamicHttpServer::start(|path| {
        if path == "/info" {
            return (
                200,
                Vec::new(),
                String::from(r#"{"universe":[{"name":"BTC"}]}"#),
            );
        }
        (404, Vec::new(), String::from("{}"))
    });
    let trade = |id: u64, time: i64| {
        format!(
            r#"{{"channel":"trades","data":[{{"coin":"BTC","side":"B","px":"{:.2}","sz":"1.0","time":{time},"hash":"0x{id:x}","tid":{id},"users":["0xa","0xb"]}}]}}"#,
            100.0 + id as f64
        )
    };
    let first_time = BASE + 10_000;
    let script0 = vec![
        WsStep::Sleep(20),
        WsStep::Text(trade(1, first_time)),
        WsStep::Sleep(20),
        WsStep::Text(trade(2, first_time + 1_000)),
        WsStep::Sleep(20),
        WsStep::Text(trade(3, first_time + 2_000)),
        WsStep::Sleep(600),
        WsStep::CloseAbrupt,
    ];
    let script1 = vec![WsStep::Sleep(2000)];
    let ws = MockWsServer::start(vec![script0, script1]);
    let provider = TickProvider {
        rest: "http://127.0.0.1:1".to_owned(),
        ws: "ws://127.0.0.1:1".to_owned(),
        hyper_rest: Some(hyper_http.base_url.clone()),
        hyper_ws: Some(ws.url.clone()),
    };
    let root = TestRoot::new();
    let mut t = launch(&root, provider);
    // Venue order: DEMO(0), BINANCE(1), BYBIT(2), OKX(3), COINBASE(4), KRAKEN(5),
    // HYPERLIQUID(6), DERIBIT(7).
    t.choose_dropdown(ids::top_venue(), 6);
    t.frame();
    t.choose_dropdown(ids::top_timeframe(), 9);
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("HYPERLIQUID"));
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::Ticks(10)));
    wait_for(
        &mut t,
        Duration::from_secs(20),
        "stream-only snapshot",
        |t| {
            t.app.pane_load_state(0) == Some(&PaneLoadState::Loaded)
                && t.app.pane_tick_stream_only(0)
                && t.app.pane_tick_history_start_ms(0) == Some(first_time)
                && t.app.pane_tick_forming_trades(0) == 3
        },
    );
    assert!(
        t.app
            .pane_tick_history_note(0)
            .is_some_and(|note| note.contains("streams live trades only")),
        "{:?}",
        t.app.pane_tick_history_note(0)
    );
    assert_eq!(
        t.app.pane_history_start(0).map(|marker| marker.time),
        Some(first_time)
    );
    // Stream-only venues have no older trade history to page: pagination is marked exhausted
    // instead of attempting a fetch that cannot succeed.
    assert!(t.app.pane_history_exhausted(0));

    // Reconnect reports the unrecoverable gap honestly instead of pretending to backfill.
    wait_for(
        &mut t,
        Duration::from_secs(20),
        "stream-only reconnect notice",
        |t| {
            t.app
                .pane_tick_history_note(0)
                .is_some_and(|note| note.contains("cannot be backfilled"))
        },
    );
    assert!(
        t.app
            .pane_feed_error(0)
            .is_some_and(|error| error.contains("tick history gap unavailable")),
        "{:?}",
        t.app.pane_feed_error(0)
    );
}
