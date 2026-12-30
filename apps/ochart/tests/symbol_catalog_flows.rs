//! App-level symbol catalog acceptance tests: background discovery against local mock HTTP/WS
//! servers, ranked search, selecting and loading non-default symbols, cache persistence and
//! reload, stale-while-revalidate refresh, failure fallback with visible status/retry, cursor
//! pagination, result cap and venue switching. All payloads are synthetic fixtures.

mod common;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use common::mocks::{
    MockWsServer, RecordingNotifier, WsStep, binance_kline_history, find_subslice,
};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::ids;
use ochart::live_feed::{AdapterProvider, LiveFeedOptions};
use ochart::probe::BlockingProbe;
use ochart::state::AppOptions;
use ochart::symbol_catalog::{
    CatalogSource, CatalogStatus, SYMBOL_CATALOG_TTL_MS, SYMBOL_RESULT_LIMIT, cache_file_path,
    format_cache, parse_cache,
};
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CanonicalSymbol, CoinbaseAdapter, ContractStyle, Expiry,
    MarketType, VenueAdapter, VolumeUnit,
};
use ochart_platform::Key;

const MINUTE: i64 = 60_000;

const BINANCE_SYMBOLS: &str = include_str!("../../../fixtures/providers/binance/symbols.json");
const BYBIT_SYMBOLS_PAGE1: &str = include_str!("../../../fixtures/providers/bybit/symbols.json");
const BYBIT_SYMBOLS_PAGE2: &str =
    include_str!("../../../fixtures/providers/bybit/symbols_page2.json");
const COINBASE_SYMBOLS_PAGE1: &str =
    include_str!("../../../fixtures/providers/coinbase/symbols.json");
const COINBASE_SYMBOLS_PAGE2: &str =
    include_str!("../../../fixtures/providers/coinbase/symbols_page2.json");
const BYBIT_HISTORY: &str = include_str!("../../../fixtures/providers/bybit/history.json");
const COINBASE_HISTORY: &str = include_str!("../../../fixtures/providers/coinbase/history.json");

fn floor_minute(ms: i64) -> i64 {
    ms - ms.rem_euclid(MINUTE)
}

type HistoryRow = (i64, f64, f64, f64, f64, f64);

fn history_rows(base: i64, count: usize) -> Vec<HistoryRow> {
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

#[derive(Clone)]
struct Scripted {
    status: u16,
    body: String,
    delay_ms: u64,
}

impl Scripted {
    fn ok(body: &str) -> Self {
        Self {
            status: 200,
            body: body.to_owned(),
            delay_ms: 0,
        }
    }

    fn status(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.to_owned(),
            delay_ms: 0,
        }
    }

    fn delayed(body: &str, delay_ms: u64) -> Self {
        Self {
            status: 200,
            body: body.to_owned(),
            delay_ms,
        }
    }
}

struct CatalogState {
    binance: VecDeque<Scripted>,
    binance_last: Scripted,
    bybit: VecDeque<Scripted>,
    bybit_last: Scripted,
    coinbase: VecDeque<Scripted>,
    coinbase_last: Scripted,
    rows: Vec<HistoryRow>,
    requests: Vec<String>,
}

impl CatalogState {
    fn next(queue: &mut VecDeque<Scripted>, last: &mut Scripted) -> Scripted {
        let response = queue.pop_front().unwrap_or_else(|| last.clone());
        *last = response.clone();
        response
    }

    fn requests_matching(&self, needle: &str) -> Vec<String> {
        self.requests
            .iter()
            .filter(|target| target.contains(needle))
            .cloned()
            .collect()
    }
}

struct CatalogServer {
    base_url: String,
    state: Arc<Mutex<CatalogState>>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    handle: Option<JoinHandle<()>>,
}

impl CatalogServer {
    fn start(rows: Vec<HistoryRow>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind catalog mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(CatalogState {
            binance: VecDeque::new(),
            binance_last: Scripted::ok(BINANCE_SYMBOLS),
            bybit: VecDeque::from([
                Scripted::ok(BYBIT_SYMBOLS_PAGE1),
                Scripted::ok(BYBIT_SYMBOLS_PAGE2),
            ]),
            bybit_last: Scripted::ok(BYBIT_SYMBOLS_PAGE2),
            coinbase: VecDeque::from([
                Scripted::ok(COINBASE_SYMBOLS_PAGE1),
                Scripted::ok(COINBASE_SYMBOLS_PAGE2),
            ]),
            coinbase_last: Scripted::ok(COINBASE_SYMBOLS_PAGE2),
            rows,
            requests: Vec::new(),
        }));
        let stop_flag = Arc::clone(&stop);
        let shared = Arc::clone(&state);
        let handle = thread::Builder::new()
            .name(String::from("mock-catalog"))
            .spawn(move || {
                while !stop_flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            serve_catalog_request(&mut stream, &shared);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(3));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn catalog mock");
        Self {
            base_url: format!("http://{addr}"),
            state,
            stop,
            addr,
            handle: Some(handle),
        }
    }

    fn set_binance(&self, responses: Vec<Scripted>) {
        let mut state = self.state.lock().expect("state");
        let last = responses
            .last()
            .cloned()
            .unwrap_or_else(|| Scripted::ok(BINANCE_SYMBOLS));
        state.binance = responses.into_iter().collect();
        state.binance_last = last;
    }

    fn push_binance(&self, response: Scripted) {
        self.state
            .lock()
            .expect("state")
            .binance
            .push_back(response);
    }

    fn requests(&self) -> Vec<String> {
        self.state.lock().expect("state").requests.clone()
    }

    fn requests_matching(&self, needle: &str) -> Vec<String> {
        self.state.lock().expect("state").requests_matching(needle)
    }
}

impl Drop for CatalogServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_catalog_request(stream: &mut TcpStream, state: &Arc<Mutex<CatalogState>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    let mut raw = Vec::new();
    let mut scratch = [0u8; 4096];
    while raw.len() < 32 * 1024 {
        match stream.read(&mut scratch) {
            Ok(0) => break,
            Ok(read) => {
                raw.extend_from_slice(&scratch[..read]);
                if find_subslice(&raw, b"\r\n\r\n").is_some() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if raw.is_empty() {
        return;
    }
    let head = String::from_utf8_lossy(&raw);
    let first_line = head.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");
    let response = {
        let mut guard = state.lock().expect("state");
        guard.requests.push(format!("{method} {target}"));
        if path == "/api/v3/exchangeInfo" {
            let mut queue = std::mem::take(&mut guard.binance);
            let mut last = guard.binance_last.clone();
            let response = CatalogState::next(&mut queue, &mut last);
            guard.binance = queue;
            guard.binance_last = last;
            response
        } else if path == "/api/v3/klines" {
            Scripted::ok(&binance_kline_history(&guard.rows))
        } else if path == "/v5/market/instruments-info" {
            let mut queue = std::mem::take(&mut guard.bybit);
            let mut last = guard.bybit_last.clone();
            let response = CatalogState::next(&mut queue, &mut last);
            guard.bybit = queue;
            guard.bybit_last = last;
            response
        } else if path == "/v5/market/kline" {
            Scripted::ok(BYBIT_HISTORY)
        } else if path == "/api/v3/brokerage/market/products" {
            let mut queue = std::mem::take(&mut guard.coinbase);
            let mut last = guard.coinbase_last.clone();
            let response = CatalogState::next(&mut queue, &mut last);
            guard.coinbase = queue;
            guard.coinbase_last = last;
            response
        } else if path.starts_with("/api/v3/brokerage/market/products/") {
            Scripted::ok(COINBASE_HISTORY)
        } else {
            Scripted::status(404, "{}")
        }
    };
    if response.delay_ms > 0 {
        thread::sleep(Duration::from_millis(response.delay_ms));
    }
    let reason = match response.status {
        200 => "OK",
        404 => "Not Found",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        response.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(response.body.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

#[derive(Clone, Default)]
struct TestProvider {
    binance: Option<(String, String)>,
    bybit: Option<(String, String)>,
    coinbase: Option<(String, String)>,
}

impl AdapterProvider for TestProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        match venue.to_ascii_uppercase().as_str() {
            "BINANCE" => self.binance.as_ref().and_then(|(rest, ws)| {
                BinanceAdapter::with_endpoints(rest, ws)
                    .ok()
                    .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>)
            }),
            "BYBIT" => self.bybit.as_ref().and_then(|(rest, ws)| {
                BybitAdapter::with_endpoints(rest, ws)
                    .ok()
                    .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>)
            }),
            "COINBASE" => self.coinbase.as_ref().and_then(|(rest, ws)| {
                CoinbaseAdapter::with_endpoints(rest, ws)
                    .ok()
                    .map(|adapter| Arc::new(adapter) as Arc<dyn VenueAdapter>)
            }),
            _ => None,
        }
    }
}

fn live_options() -> LiveFeedOptions {
    LiveFeedOptions {
        stale_after_ms: 600_000,
        delayed_after_ms: 1_000_000_000_000,
        backoff_base_ms: 20,
        backoff_max_ms: 100,
        connect_timeout_ms: 2_000,
        keepalive_override_ms: None,
    }
}

fn launch(
    root: &TestRoot,
    provider: TestProvider,
    probe: Option<Arc<BlockingProbe>>,
) -> (TestApp, RecordingNotifier) {
    let notifier = RecordingNotifier::new();
    let mut options = AppOptions::headless(root.path())
        .with_demo_bars(8)
        .with_adapter_provider(Arc::new(provider))
        .with_live_feed_options(live_options())
        .with_notifier(Box::new(notifier.clone()));
    if let Some(probe) = probe {
        options = options.with_work_hook(probe);
    }
    let app = App::open(options).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    (t, notifier)
}

fn ws_sleep() -> MockWsServer {
    MockWsServer::start(vec![vec![WsStep::Sleep(8000)]])
}

fn catalog_is(t: &TestApp, venue: &str, source: CatalogSource, count: usize) -> bool {
    t.app.symbol_catalog(venue).is_some_and(|catalog| {
        *catalog.status() == CatalogStatus::Ready
            && catalog.source() == source
            && catalog.symbol_count() == count
    })
}

/// Opens symbol search from the top ticker button, types `query` and activates the exact
/// matching row; when nothing matches exactly, closes the popup without changing the pane.
fn search_submit(t: &mut TestApp, query: &str) {
    t.open_ticker_search();
    t.set_text_input(ids::symbol_search_input(), query);
    let rows = t.app.symbol_search_rows().to_vec();
    if let Some(index) = rows
        .iter()
        .position(|row| row.ticker().eq_ignore_ascii_case(query))
        && index < 40
    {
        t.click_id(ids::symbol_search_list().child(&format!("item#{index}")));
    } else {
        t.key(Key::Escape);
    }
    t.frame();
}

fn binance_payload(entries: &[(&str, &str, &str)]) -> String {
    let symbols: Vec<String> = entries
        .iter()
        .map(|(symbol, base, quote)| {
            format!(
                r#"{{"symbol":"{symbol}","status":"TRADING","baseAsset":"{base}","quoteAsset":"{quote}","isSpotTradingAllowed":true}}"#
            )
        })
        .collect();
    format!(
        r#"{{"timezone":"UTC","serverTime":1767225600000,"symbols":[{}]}}"#,
        symbols.join(",")
    )
}

#[test]
fn binance_catalog_fetch_ranks_search_selects_non_default_symbol_and_loads_candles() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let server = CatalogServer::start(history_rows(base, 3));
    let ws = ws_sleep();
    let probe = Arc::new(BlockingProbe::new());
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, notifier) = launch(&root, provider, Some(Arc::clone(&probe)));

    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });
    // Discovery ran on a worker thread, not the UI thread.
    assert_eq!(probe.violations(), 0);
    assert!(probe.symbol_catalog_calls() >= 1);
    assert_eq!(notifier.notifications().len(), 0);
    // Cache file was written with the discovered list and the parseable header.
    let cache_path = cache_file_path(&root.workspace_dir(), "BINANCE");
    let cache_text = std::fs::read_to_string(&cache_path).expect("cache file written");
    let (cached, fetched_at) = parse_cache("BINANCE", &cache_text).expect("cache parses");
    assert_eq!(cached.len(), 9);
    assert_eq!(fetched_at, START_TIME_MS);
    assert!(cached.iter().any(|symbol| symbol.symbol() == "XAAAUSDT"));
    assert!(!cached.iter().any(|symbol| symbol.symbol() == "USDTUSD"));
    assert_eq!(server.requests_matching("/api/v3/exchangeInfo").len(), 1);

    // Ranking and search over the discovered list.
    assert_eq!(
        t.app.symbol_matches("BINANCE", "xaaausdt"),
        vec![String::from("XAAAUSDT")]
    );
    assert_eq!(
        t.app
            .symbol_matches("BINANCE", "BTC")
            .first()
            .map(String::as_str),
        Some("BTCUSDT")
    );
    assert!(t.app.symbol_matches("BINANCE", "NOPE").is_empty());
    assert_eq!(t.app.symbol_matches("BINANCE", "").len(), 9);

    // Enter in the search box selects the exact ranked match on the live venue and loads
    // candles for the discovered non-default symbol.
    search_submit(&mut t, "xaaausdt");
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    assert!(!t.app.symbol_search_open());
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });
    let klines = server.requests_matching("/api/v3/klines");
    assert!(
        klines
            .iter()
            .any(|target| target.contains("symbol=XAAAUSDT")),
        "non-default symbol history request: {klines:?}"
    );
    assert!(ws.connection_count() >= 1);

    // Typing a symbol that is not in the catalog does not switch the pane.
    search_submit(&mut t, "NOTREALUSDT");
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
}

#[test]
fn cache_persists_and_reloads_on_restart_without_refresh() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let server1 = CatalogServer::start(history_rows(base, 3));
    let ws = ws_sleep();
    {
        let provider = TestProvider {
            binance: Some((server1.base_url.clone(), ws.url.clone())),
            ..TestProvider::default()
        };
        let (mut t, _notifier) = launch(&root, provider, None);
        t.choose_venue(1);
        t.wait_until(Duration::from_secs(8), |t| {
            catalog_is(t, "BINANCE", CatalogSource::Live, 9)
        });
        search_submit(&mut t, "XAAAUSDT");
        assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
        t.wait_until(Duration::from_secs(8), |t| {
            t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
                && t.app.pane_bar_count(0) == 3
        });
        t.advance_ms(400);
        t.wait_saved();
        t.app.shutdown();
    }
    // New server on a different port: a restart must not need it for catalog discovery.
    let server2 = CatalogServer::start(history_rows(base, 3));
    let provider2 = TestProvider {
        binance: Some((server2.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t2, _notifier) = launch(&root, provider2, None);
    assert_eq!(t2.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t2.app.pane_symbol(0), Some("XAAAUSDT"));
    let catalog = t2.app.symbol_catalog("BINANCE").expect("catalog");
    assert_eq!(catalog.source(), CatalogSource::Cache);
    assert_eq!(*catalog.status(), CatalogStatus::Ready);
    assert_eq!(catalog.symbol_count(), 9);
    assert!(catalog.contains("XAAAUSDT"));
    assert_eq!(catalog.fetched_at_ms(), Some(START_TIME_MS));
    // Fresh cache: no exchangeInfo request on restart, and the cached non-default symbol
    // still loads candles.
    t2.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });
    t2.frame_n(4);
    assert!(
        server2.requests_matching("/api/v3/exchangeInfo").is_empty(),
        "fresh cache must not refresh: {:?}",
        server2.requests()
    );
    assert!(
        server2
            .requests_matching("/api/v3/klines")
            .iter()
            .any(|target| target.contains("symbol=XAAAUSDT"))
    );
}

#[test]
fn stale_catalog_refreshes_in_background_and_keeps_symbols_while_loading() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let server = CatalogServer::start(history_rows(base, 3));
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });

    let updated = binance_payload(&[
        ("BTCUSDT", "BTC", "USDT"),
        ("ETHUSDT", "ETH", "USDT"),
        ("XAAAUSDT", "XAAA", "USDT"),
        ("XNEWUSDT", "XNEW", "USDT"),
    ]);
    server.set_binance(vec![Scripted::delayed(&updated, 500)]);
    // Age the catalog past the 24 h TTL; typing in the search box triggers a background
    // refresh (stale-while-revalidate).
    t.advance_ms(SYMBOL_CATALOG_TTL_MS + 1_000);
    t.open_ticker_search();
    t.set_text_input(ids::symbol_search_input(), "x");
    let catalog = t.app.symbol_catalog("BINANCE").expect("catalog");
    assert_eq!(*catalog.status(), CatalogStatus::Loading);
    assert_eq!(
        catalog.symbol_count(),
        9,
        "stale symbols stay searchable while loading"
    );
    assert_eq!(
        t.app.symbol_matches("BINANCE", "XAAA"),
        vec![String::from("XAAAUSDT")]
    );
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 4)
    });
    assert!(
        t.app
            .symbol_catalog("BINANCE")
            .is_some_and(|catalog| catalog.contains("XNEWUSDT"))
    );
    let cache_text = std::fs::read_to_string(cache_file_path(&root.workspace_dir(), "BINANCE"))
        .expect("cache rewritten");
    let (cached, fetched_at) = parse_cache("BINANCE", &cache_text).expect("cache parses");
    assert_eq!(cached.len(), 4);
    assert_eq!(fetched_at, START_TIME_MS + SYMBOL_CATALOG_TTL_MS + 1_000);
    assert!(cached.iter().any(|symbol| symbol.symbol() == "XNEWUSDT"));

    // A failed stale refresh keeps the held symbols and surfaces the error; the cache file
    // is not touched.
    server.push_binance(Scripted::status(503, "{}"));
    t.advance_ms(SYMBOL_CATALOG_TTL_MS + 1_000);
    t.set_text_input(ids::symbol_search_input(), "xy");
    t.wait_until(Duration::from_secs(8), |t| {
        matches!(
            t.app.symbol_catalog("BINANCE").map(|catalog| catalog.status()),
            Some(CatalogStatus::Failed(message)) if message.contains("HTTP status 503")
        )
    });
    let catalog = t.app.symbol_catalog("BINANCE").expect("catalog");
    assert_eq!(catalog.symbol_count(), 4);
    assert!(catalog.contains("XNEWUSDT"));
    let status = t
        .app
        .symbol_catalog("BINANCE")
        .map(ochart::symbol_catalog::VenueCatalog::status);
    assert!(matches!(status, Some(CatalogStatus::Failed(_))));
    assert_eq!(
        t.app.symbol_matches("BINANCE", "XNEW"),
        vec![String::from("XNEWUSDT")]
    );
    let cache_text = std::fs::read_to_string(cache_file_path(&root.workspace_dir(), "BINANCE"))
        .expect("cache intact");
    let (cached, _) = parse_cache("BINANCE", &cache_text).expect("cache parses");
    assert_eq!(cached.len(), 4);

    // Explicit retry recovers and replaces the held list.
    let recovered = binance_payload(&[
        ("BTCUSDT", "BTC", "USDT"),
        ("ETHUSDT", "ETH", "USDT"),
        ("XRETRYUSDT", "XRETRY", "USDT"),
        ("XAAAUSDT", "XAAA", "USDT"),
        ("XNEWUSDT", "XNEW", "USDT"),
    ]);
    server.push_binance(Scripted::ok(&recovered));
    assert!(t.app.refresh_symbol_catalog("BINANCE"));
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 5)
    });
    assert!(
        t.app
            .symbol_catalog("BINANCE")
            .is_some_and(|catalog| catalog.contains("XRETRYUSDT"))
    );
}

#[test]
fn catalog_failure_keeps_defaults_shows_status_row_and_retry_recovers() {
    let root = TestRoot::new();
    let base = floor_minute(START_TIME_MS) - 3 * MINUTE;
    let server = CatalogServer::start(history_rows(base, 3));
    server.set_binance(vec![Scripted::status(500, r#"{"msg":"boom"}"#)]);
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, notifier) = launch(&root, provider, None);
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        matches!(
            t.app.symbol_catalog("BINANCE").map(|catalog| catalog.status()),
            Some(CatalogStatus::Failed(message)) if message.contains("HTTP status 500")
        )
    });
    let catalog = t.app.symbol_catalog("BINANCE").expect("catalog");
    assert_eq!(catalog.source(), CatalogSource::Default);
    assert_eq!(catalog.symbol_count(), 8, "default symbols kept on failure");
    // Live feed still works: the default symbol loads its history despite the catalog error.
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(notifier.notifications().len(), 0);
    assert!(!cache_file_path(&root.workspace_dir(), "BINANCE").exists());

    // Opening symbol search from the ticker button surfaces the catalog failure in the
    // summary and keeps the default symbol rows searchable.
    t.open_ticker_search();
    let summary = t.app.symbol_search_summary();
    assert!(
        summary.contains("refresh failed"),
        "summary must surface the error: {summary}"
    );
    assert!(
        t.app.symbol_search_rows().iter().any(|row| {
            row.primary_hit()
                .is_some_and(|hit| hit.venue == "BINANCE" && hit.symbol.symbol() == "BTCUSDT")
        }),
        "default symbols stay available on failure"
    );
    t.key(Key::Escape);

    // An explicit catalog retry succeeds and replaces the held list.
    server.push_binance(Scripted::ok(BINANCE_SYMBOLS));
    assert!(t.app.refresh_symbol_catalog("BINANCE"));
    t.frame();
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });
    assert!(
        t.app
            .symbol_catalog("BINANCE")
            .is_some_and(|catalog| catalog.contains("XAAAUSDT"))
    );
    assert!(cache_file_path(&root.workspace_dir(), "BINANCE").exists());
}

#[test]
fn coinbase_cursor_pagination_lists_all_pages_and_loads_page2_symbol() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    let ws = ws_sleep();
    let provider = TestProvider {
        coinbase: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    // Venue picker: DEMO(0), BINANCE(1), BYBIT(2), OKX(3), COINBASE(4).
    t.choose_venue(4);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "COINBASE", CatalogSource::Live, 7)
    });
    let products = server.requests_matching("/api/v3/brokerage/market/products?");
    assert_eq!(products.len(), 2, "two cursor pages: {products:?}");
    assert!(products[0].contains("limit=250"), "{}", products[0]);
    assert!(products[1].contains("cursor="), "{}", products[1]);
    let catalog = t.app.symbol_catalog("COINBASE").expect("catalog");
    assert!(catalog.contains("XGGG-INR"));
    assert!(catalog.contains("BTC-USD"));

    // A symbol that only exists on page 2 is searchable and loads candles.
    search_submit(&mut t, "xggg-inr");
    assert_eq!(t.app.pane_symbol(0), Some("XGGG-INR"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 10
    });
    let candles = server.requests_matching("/products/XGGG-INR/candles");
    assert!(
        !candles.is_empty(),
        "page-2 symbol candles request: {:?}",
        server.requests()
    );
}

#[test]
fn venue_switch_keeps_valid_catalog_symbol_and_falls_back_to_default() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    let ws = ws_sleep();
    let rest = server.base_url.clone();
    let provider = TestProvider {
        binance: Some((rest.clone(), ws.url.clone())),
        bybit: Some((rest.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });
    search_submit(&mut t, "XAAAUSDT");
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });

    // Startup prewarms every configured venue in the background. Wait for Bybit's prewarm
    // to finish before switching so the shared ticker XAAAUSDT is deterministically kept.
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BYBIT", CatalogSource::Live, 8)
    });
    t.choose_venue(2);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BYBIT", CatalogSource::Live, 8)
    });
    assert_eq!(t.app.pane_venue(0), Some("BYBIT"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    let bybit_pages = server.requests_matching("/v5/market/instruments-info");
    assert_eq!(
        bybit_pages.len(),
        2,
        "Bybit cursor pagination: {bybit_pages:?}"
    );
    assert!(
        bybit_pages[1].contains("nextPageCursor=c3ludGhldGljLXBhZ2UtMg%3D%3D"),
        "{}",
        bybit_pages[1]
    );
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 10
    });

    // XAAAUSDT is listed by both venues: selecting it on Bybit and switching back to Binance
    // keeps it because it is in the discovered Binance catalog.
    search_submit(&mut t, "XAAAUSDT");
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && server
                .requests_matching("/v5/market/kline")
                .iter()
                .any(|target| target.contains("symbol=XAAAUSDT"))
    });
    t.choose_venue(1);
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });
    // The fresh Binance catalog was not re-fetched.
    assert_eq!(server.requests_matching("/api/v3/exchangeInfo").len(), 1);

    // XHHHUSDT exists only on Bybit (its catalog fixture). Switching back to Binance picks
    // the first canonical Binance default instead of an invalid symbol.
    t.choose_venue(2);
    assert_eq!(t.app.pane_venue(0), Some("BYBIT"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 10
    });
    search_submit(&mut t, "XHHHUSDT");
    assert_eq!(t.app.pane_symbol(0), Some("XHHHUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && server
                .requests_matching("/v5/market/kline")
                .iter()
                .any(|target| target.contains("symbol=XHHHUSDT"))
    });
    t.choose_venue(1);
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    t.wait_until(Duration::from_secs(8), |t| {
        t.app.pane_load_state(0) == Some(&ochart::state::PaneLoadState::Loaded)
            && t.app.pane_bar_count(0) == 3
    });
    assert_eq!(server.requests_matching("/api/v3/exchangeInfo").len(), 1);
}

#[test]
fn dropdown_caps_results_and_shows_total_and_status_in_status_row() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    let entries: Vec<(String, String)> = (0..120)
        .map(|index| (format!("SYM{index:03}USDT"), format!("SYM{index:03}")))
        .collect();
    let refs: Vec<(&str, &str, &str)> = entries
        .iter()
        .map(|(symbol, base)| (symbol.as_str(), base.as_str(), "USDT"))
        .collect();
    server.set_binance(vec![Scripted::ok(&binance_payload(&refs))]);
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 120)
    });
    // Active BTCUSDT is not in the discovered catalog at all; the ticker button still
    // reports the active pane symbol rather than the first alphabetical match.
    t.frame();
    assert_eq!(
        t.ensure_node(ids::top_ticker()).name,
        "BINANCE: BTCUSDT",
        "active symbol missing from the catalog must still display"
    );
    t.open_ticker_search();
    t.set_text_input(ids::symbol_search_input(), "sym");
    let matches = t.app.symbol_matches("BINANCE", "sym");
    assert_eq!(matches.len(), SYMBOL_RESULT_LIMIT);
    assert_eq!(matches[0], "SYM000USDT");
    let summary = t.app.symbol_search_summary();
    assert!(
        summary.contains("120"),
        "summary reports the total: {summary}"
    );
    // Selecting the first ranked popup row loads that symbol and updates the ticker button.
    t.click_id(ids::symbol_search_list().child("item#0"));
    t.frame();
    assert_eq!(t.app.pane_symbol(0), Some("SYM000USDT"));
    assert_eq!(t.ensure_node(ids::top_ticker()).name, "BINANCE: SYM000USDT");
}

#[test]
fn dropdown_shows_active_symbol_past_cap_and_enter_empty_keeps_symbol() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    // Alphabetically the 60 AAA* symbols precede the active default BTCUSDT, pushing it past
    // the 30-row result cap once discovery stores the list sorted.
    let mut entries: Vec<(String, String)> = (0..60)
        .map(|index| (format!("AAA{index:03}USDT"), format!("AAA{index:03}")))
        .collect();
    entries.push((String::from("BTCUSDT"), String::from("BTC")));
    let refs: Vec<(&str, &str, &str)> = entries
        .iter()
        .map(|(symbol, base)| (symbol.as_str(), base.as_str(), "USDT"))
        .collect();
    server.set_binance(vec![Scripted::ok(&binance_payload(&refs))]);
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 61)
    });
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(
        t.app
            .symbol_matches("BINANCE", "")
            .first()
            .map(String::as_str),
        Some("AAA000USDT"),
        "empty-search catalog order starts with the AAA* symbols, not BTCUSDT"
    );
    t.frame();
    let ticker = t.ensure_node(ids::top_ticker());
    assert_eq!(ticker.role, ochart_ui::Role::Button);
    assert_eq!(
        ticker.name, "BINANCE: BTCUSDT",
        "ticker button must show the active pane symbol, not the first alphabetical match"
    );
    let tree = t.app.uia_tree().expect("uia tree").clone();
    assert_eq!(
        tree.node(ids::top_ticker().raw())
            .expect("ticker button")
            .name,
        "BINANCE: BTCUSDT"
    );
    // Opening the popup reports the full catalog total and closing it keeps the active symbol.
    t.open_ticker_search();
    t.choose_dropdown(ids::symbol_search_source(), 1); // BINANCE
    assert!(
        t.app.symbol_search_summary().contains("61"),
        "source-scoped summary reports the full catalog total: {}",
        t.app.symbol_search_summary()
    );
    t.key(Key::Escape);
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    // A whitespace-only query behaves like an empty one in the popup; closing without
    // selecting keeps the active symbol.
    t.open_ticker_search();
    t.choose_dropdown(ids::symbol_search_source(), 1); // BINANCE
    t.set_text_input(ids::symbol_search_input(), "   ");
    assert_eq!(t.app.symbol_search_query(), "   ");
    assert!(
        t.app.symbol_search_summary().contains("61"),
        "whitespace-only query shows the full source catalog: {}",
        t.app.symbol_search_summary()
    );
    t.key(Key::Escape);
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
}

#[test]
fn corrupt_cache_is_quarantined_with_warning_and_defaults_used() {
    let root = TestRoot::new();
    std::fs::create_dir_all(root.workspace_dir()).expect("workspace dir");
    let cache_path = cache_file_path(&root.workspace_dir(), "BINANCE");
    std::fs::write(&cache_path, "not a cache file\n").expect("write corrupt cache");
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    let warnings = t.app.load_warnings().join("\n");
    assert!(
        warnings.contains("Symbol catalog cache for BINANCE was corrupt"),
        "corrupt cache warning is visible: {warnings}"
    );
    // The corrupt file is quarantined (its bytes move to .corrupt); startup prewarm may
    // already have fetched a fresh v3 catalog and rewritten symbols-binance.cache, so only
    // the quarantined copy and the catalog content are deterministic here.
    let quarantined = root.workspace_dir().join("symbols-binance.cache.corrupt");
    assert_eq!(
        std::fs::read_to_string(&quarantined).expect("quarantined corrupt cache"),
        "not a cache file\n"
    );
    let catalog = t.app.symbol_catalog("BINANCE").expect("catalog");
    assert!(
        matches!(
            catalog.source(),
            CatalogSource::Default | CatalogSource::Live
        ),
        "source {:?}",
        catalog.source()
    );
    assert!(matches!(catalog.symbol_count(), 8 | 9));
    if catalog.source() == CatalogSource::Live {
        assert!(cache_path.exists(), "prewarmed fresh cache written");
        let text = std::fs::read_to_string(&cache_path).expect("fresh cache");
        assert!(text.starts_with("ochart-symbol-cache\tv3\tBINANCE\t"));
    }
    // Selecting the venue ensures a fresh discovery replaced the corrupt cache cleanly.
    t.choose_venue(1);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });
    assert!(cache_path.exists());
    let text = std::fs::read_to_string(&cache_path).expect("fresh cache");
    let (cached, _) = parse_cache("BINANCE", &text).expect("fresh v3 cache parses");
    assert_eq!(cached.len(), 9);
}

#[test]
fn one_failing_source_shows_notice_and_never_blocks_other_sources() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    server.set_binance(vec![Scripted::status(503, r#"{"msg":"busy"}"#)]);
    let ws = ws_sleep();
    let rest = server.base_url.clone();
    let provider = TestProvider {
        binance: Some((rest.clone(), ws.url.clone())),
        bybit: Some((rest.clone(), ws.url.clone())),
        coinbase: Some((rest.clone(), ws.url.clone())),
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BYBIT", CatalogSource::Live, 8)
            && catalog_is(t, "COINBASE", CatalogSource::Live, 7)
            && matches!(
                t.app.symbol_catalog("BINANCE").map(|c| c.status()),
                Some(CatalogStatus::Failed(message)) if message.contains("HTTP status 503")
            )
    });
    let notices: Vec<String> = t
        .app
        .venue_catalog()
        .iter()
        .filter_map(|info| {
            let catalog = t.app.symbol_catalog(&info.code)?;
            match catalog.status() {
                CatalogStatus::Failed(message) => Some(format!(
                    "{}: {}",
                    info.code,
                    message.lines().next().unwrap_or(message).trim()
                )),
                _ => None,
            }
        })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("BINANCE:") && notices[0].contains("HTTP status 503"),
        "{notices:?}"
    );
    let binance = t.app.symbol_catalog("BINANCE").expect("binance catalog");
    assert_eq!(binance.source(), CatalogSource::Default);
    assert_eq!(binance.symbol_count(), 8, "defaults kept on failure");
    assert!(!cache_file_path(&root.workspace_dir(), "BINANCE").exists());

    // An explicit retry after the source recovers clears the notice and caches the list.
    server.push_binance(Scripted::ok(BINANCE_SYMBOLS));
    assert!(t.app.refresh_symbol_catalog("BINANCE"));
    t.wait_until(Duration::from_secs(8), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 9)
    });
    assert!(!matches!(
        t.app.symbol_catalog("BINANCE").map(|c| c.status()),
        Some(CatalogStatus::Failed(_))
    ));
    let cached = parse_cache(
        "BINANCE",
        &std::fs::read_to_string(cache_file_path(&root.workspace_dir(), "BINANCE"))
            .expect("cache written"),
    )
    .expect("cache parses");
    assert_eq!(cached.0.len(), 9);
}

#[test]
fn large_catalog_fetches_caches_and_is_searchable() {
    let root = TestRoot::new();
    let server = CatalogServer::start(history_rows(floor_minute(START_TIME_MS) - 3 * MINUTE, 3));
    let mut entries: Vec<String> = Vec::with_capacity(25_000);
    for index in 0..25_000 {
        let name = format!("SYM{index:05}");
        entries.push(format!(
            r#"{{"symbol":"{name}USDT","status":"TRADING","baseAsset":"{name}","quoteAsset":"USDT","isSpotTradingAllowed":true}}"#
        ));
    }
    let payload = format!(r#"{{"symbols":[{}]}}"#, entries.join(","));
    server.set_binance(vec![Scripted::ok(&payload)]);
    let ws = ws_sleep();
    let provider = TestProvider {
        binance: Some((server.base_url.clone(), ws.url.clone())),
        ..TestProvider::default()
    };
    let (mut t, _notifier) = launch(&root, provider, None);
    t.wait_until(Duration::from_secs(20), |t| {
        catalog_is(t, "BINANCE", CatalogSource::Live, 25_000)
    });
    assert_eq!(
        t.app.symbol_matches("BINANCE", "SYM12345USDT"),
        vec![String::from("SYM12345USDT")]
    );
    let cached = parse_cache(
        "BINANCE",
        &std::fs::read_to_string(cache_file_path(&root.workspace_dir(), "BINANCE"))
            .expect("large cache written"),
    )
    .expect("large cache parses");
    assert_eq!(cached.0.len(), 25_000);
    assert_eq!(cached.0[0].symbol(), "SYM00000USDT");
    assert_eq!(cached.0[24_999].symbol(), "SYM24999USDT");
    assert!(t.app.venue_catalog().iter().all(|info| !matches!(
        t.app.symbol_catalog(&info.code).map(|c| c.status()),
        Some(CatalogStatus::Failed(_))
    )));
}

#[test]
fn cache_v3_migrates_v1_v2_and_keeps_spot_perp_and_dated_futures_distinct() {
    let root = TestRoot::new();
    std::fs::create_dir_all(root.workspace_dir()).expect("workspace dir");
    let expiry = Expiry::parse("2026-03-27").expect("expiry");
    let spot = CanonicalSymbol::new_with_metadata(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT",
        "BTC",
        "USDT",
        "BTC / USDT",
        MarketType::Spot,
    )
    .expect("spot");
    let perp = CanonicalSymbol::new_with_metadata(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT PERP",
        "BTC",
        "USDT",
        "BTC Perpetual",
        MarketType::Perpetual,
    )
    .expect("perp");
    let future = CanonicalSymbol::for_instrument(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT_270326",
        "BTC/USDT 27MAR26",
        "BTC",
        "USDT",
        "BTC 27MAR26 Future",
        MarketType::Future,
        Some(expiry),
        ContractStyle::Linear,
        VolumeUnit::Contracts,
        Some(100.0),
    )
    .expect("future");

    // v3 cache carries duplicated and unsorted rows with identical tickers but distinct
    // market identities; loading must deduplicate by full identity, not by ticker.
    let v3 = format_cache(
        "BINANCE",
        &[
            perp.clone(),
            spot.clone(),
            perp.clone(),
            future.clone(),
            spot.clone(),
        ],
        START_TIME_MS,
    );
    std::fs::write(cache_file_path(&root.workspace_dir(), "BINANCE"), v3).expect("v3 cache");

    // Legacy v2 (market type + description, no expiry/contract metadata) and v1 (spot only)
    // caches still load as Spot/None for the derivative fields.
    let bybit_perp = CanonicalSymbol::new_with_metadata(
        "BYBIT",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT",
        "BTC",
        "USDT",
        "BTC Perpetual",
        MarketType::Perpetual,
    )
    .expect("bybit perp");
    let bybit_v2 = format!("ochart-symbol-cache\tv2\tBYBIT\t{START_TIME_MS}\n");
    let mut bybit_v2 = bybit_v2;
    bybit_v2.push_str(&format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        bybit_perp.symbol(),
        bybit_perp.venue_symbol(),
        bybit_perp.display_name(),
        bybit_perp.base(),
        bybit_perp.quote(),
        bybit_perp.market_type().id(),
        bybit_perp.description()
    ));
    std::fs::write(cache_file_path(&root.workspace_dir(), "BYBIT"), bybit_v2).expect("v2 cache");

    let coinbase_spot =
        CanonicalSymbol::new("COINBASE", "BTC-USD", "BTC-USD", "BTC/USD", "BTC", "USD")
            .expect("coinbase spot");
    let coinbase_v1 = format!(
        "ochart-symbol-cache\tv1\tCOINBASE\t{START_TIME_MS}\n{}\t{}\t{}\t{}\t{}\n",
        coinbase_spot.symbol(),
        coinbase_spot.venue_symbol(),
        coinbase_spot.display_name(),
        coinbase_spot.base(),
        coinbase_spot.quote()
    );
    std::fs::write(
        cache_file_path(&root.workspace_dir(), "COINBASE"),
        coinbase_v1,
    )
    .expect("v1 cache");

    // No adapters are registered (TestProvider::default), so cached lists stay authoritative.
    let (mut t, _notifier) = launch(&root, TestProvider::default(), None);
    assert!(
        t.app.load_warnings().is_empty(),
        "{:?}",
        t.app.load_warnings()
    );
    let binance = t.app.symbol_catalog("BINANCE").expect("binance catalog");
    assert_eq!(binance.source(), CatalogSource::Cache);
    assert_eq!(
        binance.symbol_count(),
        3,
        "BTCUSDT spot/perp/future stay distinct"
    );
    let identities: Vec<(&str, MarketType, Option<Expiry>)> = binance
        .symbols()
        .iter()
        .map(|s| (s.symbol(), s.market_type(), s.expiry()))
        .collect();
    assert_eq!(
        identities,
        vec![
            ("BTCUSDT", MarketType::Spot, None),
            ("BTCUSDT", MarketType::Perpetual, None),
            ("BTCUSDT", MarketType::Future, Some(expiry)),
        ]
    );
    let cached_future = &binance.symbols()[2];
    assert_eq!(cached_future.contract_style(), ContractStyle::Linear);
    assert_eq!(cached_future.volume_unit(), VolumeUnit::Contracts);
    assert_eq!(cached_future.contract_size(), Some(100.0));

    let bybit = t.app.symbol_catalog("BYBIT").expect("bybit catalog");
    assert_eq!(bybit.source(), CatalogSource::Cache);
    assert_eq!(bybit.symbol_count(), 1);
    assert_eq!(bybit.symbols()[0].market_type(), MarketType::Perpetual);
    assert!(bybit.symbols()[0].expiry().is_none());
    assert_eq!(bybit.symbols()[0].contract_style(), ContractStyle::Spot);
    assert_eq!(bybit.symbols()[0].volume_unit(), VolumeUnit::BaseAsset);

    let coinbase = t.app.symbol_catalog("COINBASE").expect("coinbase catalog");
    assert_eq!(coinbase.source(), CatalogSource::Cache);
    assert_eq!(coinbase.symbol_count(), 1);
    assert_eq!(coinbase.symbols()[0], coinbase_spot);

    // Search sees the three distinct BINANCE BTCUSDT rows, not a single collapsed identity.
    t.open_ticker_search();
    t.set_text_input(ids::symbol_search_input(), "binance:btcusdt");
    let hits: Vec<_> = t
        .app
        .symbol_search_rows()
        .iter()
        .filter_map(|row| row.primary_hit())
        .collect();
    assert_eq!(
        hits.len(),
        3,
        "distinct rows for spot, perp and dated future"
    );
    assert_eq!(
        hits.iter()
            .map(|hit| hit.symbol.market_type())
            .collect::<Vec<_>>(),
        vec![MarketType::Spot, MarketType::Perpetual, MarketType::Future]
    );
    assert_eq!(hits[2].symbol.expiry(), Some(expiry));
}
