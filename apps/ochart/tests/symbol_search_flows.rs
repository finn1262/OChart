//! App-level acceptance tests for the centred multi-source symbol search popup (issues #83/#88):
//! open via the single ticker button, by typing on the focused chart and via the palette
//! command / shortcut; focused search input with current symbol selected; category chip,
//! source/type/exchange-type filters from loaded catalogs only; virtualized grouped rows with
//! highlighted matches, OChart vector badges, market badges and source names; '+N' group
//! expansion, keyboard and pointer navigation, failed-source notices and local filtering
//! latency; loading the chosen venue + symbol in one edit; cache v3 / v2 / v1 compatibility and
//! startup prewarm of every live venue. All payloads are synthetic provider-shaped fixtures
//! served by a local mock.

mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use common::mocks::{MockWsServer, WsStep, find_subslice};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::commands::{CMD_LAYOUT_HORIZONTAL, CMD_SEARCH_SYMBOL};
use ochart::ids;
use ochart::live_feed::AdapterProvider;
use ochart::state::AppOptions;
use ochart::symbol_catalog::{
    CatalogSource, CatalogStatus, cache_file_path, format_cache, parse_cache,
};
use ochart::symbol_search::{SearchHit, SearchRow};
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CanonicalSymbol, CoinbaseAdapter, ContractStyle, DeribitAdapter,
    Expiry, HyperliquidAdapter, KrakenAdapter, MarketType, OkxAdapter, VenueAdapter, VolumeUnit,
};
use ochart_engine::DrawingTool;
use ochart_platform::{InputEvent, Key, Modifiers};
use ochart_render::DisplayItem;
use ochart_ui::{Role, StateFlags};

const BINANCE_SYMBOLS: &str = include_str!("../../../fixtures/providers/binance/symbols.json");
const BYBIT_PAGE1: &str = include_str!("../../../fixtures/providers/bybit/symbols.json");
const BYBIT_PAGE2: &str = include_str!("../../../fixtures/providers/bybit/symbols_page2.json");
const OKX_SYMBOLS: &str = include_str!("../../../fixtures/providers/okx/symbols.json");
const COINBASE_PAGE1: &str = include_str!("../../../fixtures/providers/coinbase/symbols.json");
const COINBASE_PAGE2: &str =
    include_str!("../../../fixtures/providers/coinbase/symbols_page2.json");
const KRAKEN_SYMBOLS: &str = include_str!("../../../fixtures/providers/kraken/symbols.json");
const HYPERLIQUID_SYMBOLS: &str =
    include_str!("../../../fixtures/providers/hyperliquid/symbols.json");
const DERIBIT_SYMBOLS: &str = include_str!("../../../fixtures/providers/deribit/symbols.json");

const EXPECTED_COUNTS: &[(&str, usize)] = &[
    ("BINANCE", 9),
    ("BYBIT", 8),
    ("OKX", 7),
    ("COINBASE", 7),
    ("KRAKEN", 11),
    ("HYPERLIQUID", 5),
    ("DERIBIT", 6),
];
const TOTAL_FIXTURE_SYMBOLS: usize = 53;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn ctrl_shift() -> Modifiers {
    Modifiers::NONE.with_ctrl().with_shift()
}

#[derive(Clone)]
struct AllVenuesProvider {
    rest: String,
    ws: String,
}

impl AdapterProvider for AllVenuesProvider {
    fn adapter(&self, venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        let rest = self.rest.as_str();
        let ws = self.ws.as_str();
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

struct SearchState {
    requests: Vec<String>,
    binance_body: String,
    fail_kraken: bool,
}

struct SearchServer {
    base_url: String,
    state: Arc<Mutex<SearchState>>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    handle: Option<JoinHandle<()>>,
}

impl SearchServer {
    fn start() -> Self {
        Self::with_binance(BINANCE_SYMBOLS)
    }

    fn with_kraken_failure() -> Self {
        let server = Self::start();
        server.state.lock().expect("state").fail_kraken = true;
        server
    }

    fn with_binance(binance_body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind search mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(SearchState {
            requests: Vec::new(),
            binance_body: binance_body.to_owned(),
            fail_kraken: false,
        }));
        let stop_flag = Arc::clone(&stop);
        let shared = Arc::clone(&state);
        let handle = thread::Builder::new()
            .name(String::from("mock-symbol-search"))
            .spawn(move || {
                while !stop_flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => serve_request(&mut stream, &shared),
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn search mock");
        Self {
            base_url: format!("http://{addr}"),
            state,
            stop,
            addr,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> Vec<String> {
        self.state.lock().expect("state").requests.clone()
    }

    fn requests_matching(&self, needle: &str) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|target| target.contains(needle))
            .collect()
    }
}

impl Drop for SearchServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_request(stream: &mut TcpStream, state: &Arc<Mutex<SearchState>>) {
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
    let binance_body = {
        let mut guard = state.lock().expect("state");
        guard.requests.push(format!("{method} {target}"));
        guard.binance_body.clone()
    };
    if method == "GET" && path == "/0/public/AssetPairs" && state.lock().expect("state").fail_kraken
    {
        let head = "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(b"{}");
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }
    let body: &str = match (method, path) {
        ("GET", "/api/v3/exchangeInfo") => binance_body.as_str(),
        ("GET", "/v5/market/instruments-info") => {
            if target.contains("nextPageCursor=") {
                BYBIT_PAGE2
            } else {
                BYBIT_PAGE1
            }
        }
        ("GET", "/api/v5/public/instruments") => OKX_SYMBOLS,
        ("GET", "/api/v3/brokerage/market/products") => {
            if target.contains("cursor=") {
                COINBASE_PAGE2
            } else {
                COINBASE_PAGE1
            }
        }
        ("GET", "/0/public/AssetPairs") => KRAKEN_SYMBOLS,
        ("POST", "/info") => HYPERLIQUID_SYMBOLS,
        ("GET", "/api/v2/public/get_instruments") => DERIBIT_SYMBOLS,
        _ => {
            let head = "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(b"{}");
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn sleep_ws() -> MockWsServer {
    MockWsServer::start(vec![vec![WsStep::Sleep(8000)]])
}

fn launch(root: &TestRoot, server: &SearchServer, ws: &MockWsServer) -> TestApp {
    let provider = AllVenuesProvider {
        rest: server.base_url.clone(),
        ws: ws.url.clone(),
    };
    let options = AppOptions::headless(root.path())
        .with_demo_bars(8)
        .with_adapter_provider(Arc::new(provider));
    let app = App::open(options).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn wait_all_live(t: &mut TestApp, binance_count: usize) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let ok = EXPECTED_COUNTS.iter().all(|(venue, count)| {
            let expected = if *venue == "BINANCE" {
                binance_count
            } else {
                *count
            };
            t.app.symbol_catalog(venue).is_some_and(|catalog| {
                *catalog.status() == CatalogStatus::Ready
                    && catalog.source() == CatalogSource::Live
                    && catalog.symbol_count() == expected
            })
        });
        if ok || Instant::now() >= deadline {
            if !ok {
                let status = EXPECTED_COUNTS
                    .iter()
                    .map(|(venue, count)| {
                        let catalog = t.app.symbol_catalog(venue);
                        format!(
                            "{venue}:want{count}={:?}/{:?}/{}",
                            catalog.map(|c| c.source()),
                            catalog.map(|c| c.status()),
                            catalog.map_or(0, |c| c.symbol_count())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!("WAIT ALL LIVE FAIL: {status}");
            }
            break;
        }
        t.frame();
    }
}
/// One flattened hit with the fields the popup displays.
#[derive(Clone, Debug)]
struct FlatHit {
    venue: String,
    ticker: String,
    description: String,
    market: MarketType,
    symbol_highlights: Vec<(usize, usize)>,
    description_highlights: Vec<(usize, usize)>,
}

impl From<&SearchHit> for FlatHit {
    fn from(hit: &SearchHit) -> Self {
        Self {
            venue: hit.venue.clone(),
            ticker: hit.symbol.symbol().to_owned(),
            description: hit.symbol.description().to_owned(),
            market: hit.symbol.market_type(),
            symbol_highlights: hit.symbol_highlights.clone(),
            description_highlights: hit.description_highlights.clone(),
        }
    }
}

/// One row of the flattened virtual list (group header + expanded source rows).
#[derive(Clone, Debug)]
enum DisplayEntry {
    Hit(FlatHit),
    Group {
        ticker: String,
        extra: usize,
        hits: Vec<FlatHit>,
        expanded: bool,
    },
}

impl DisplayEntry {
    fn ticker(&self) -> &str {
        match self {
            Self::Hit(hit) => &hit.ticker,
            Self::Group { ticker, .. } => ticker,
        }
    }

    fn first(&self) -> &FlatHit {
        match self {
            Self::Hit(hit) => hit,
            Self::Group { hits, .. } => hits
                .first()
                .unwrap_or_else(|| panic!("group {} has hits", self.ticker())),
        }
    }
}

/// Flattens grouped presentation rows into the exact display order of the virtual list.
fn display_entries(rows: &[SearchRow]) -> Vec<DisplayEntry> {
    let mut out = Vec::new();
    for row in rows {
        match row {
            SearchRow::Hit(hit) => out.push(DisplayEntry::Hit(FlatHit::from(hit.as_ref()))),
            SearchRow::Group {
                ticker,
                hits,
                expanded,
            } => {
                let flat: Vec<FlatHit> = hits.iter().map(FlatHit::from).collect();
                out.push(DisplayEntry::Group {
                    ticker: ticker.clone(),
                    extra: hits.len().saturating_sub(1),
                    hits: flat.clone(),
                    expanded: *expanded,
                });
                if *expanded {
                    for hit in flat {
                        out.push(DisplayEntry::Hit(hit));
                    }
                }
            }
        }
    }
    out
}

/// Every underlying hit, regardless of group collapse.
fn all_hits(rows: &[SearchRow]) -> Vec<FlatHit> {
    rows.iter()
        .flat_map(|row| match row {
            SearchRow::Hit(hit) => vec![FlatHit::from(hit.as_ref())],
            SearchRow::Group { hits, .. } => hits.iter().map(FlatHit::from).collect(),
        })
        .collect()
}

/// All visible painted text, including highlighted `label_highlighted` segments.
fn painted_text(t: &TestApp) -> String {
    t.output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn open_ticker(t: &mut TestApp) {
    t.click_id(ids::top_ticker());
    t.frame();
    t.frame();
}

fn clear_query(t: &mut TestApp) {
    t.click_id(ids::symbol_search_clear());
    t.frame();
}

/// Centre of a group row's painted '+N' / '-N' badge text.
fn group_toggle_center(t: &TestApp, row: usize, label: &str) -> (f32, f32) {
    let item = t
        .node(ids::symbol_search_list().child(&format!("item#{row}")))
        .unwrap_or_else(|| panic!("virtual list row {row} not realized"));
    for entry in &t.output().display_list.items {
        if let DisplayItem::Text { text, x, y, .. } = entry
            && text == label
            && *y >= item.bounds.y
            && *y <= item.bounds.bottom()
        {
            return (*x + 10.0, *y + 8.0);
        }
    }
    panic!("group toggle {label} not painted in row {row}");
}
/// Waits until the mock server recorded at least `count` requests containing `needle`
/// (history requests run on background worker threads).
fn wait_request_count(t: &mut TestApp, server: &SearchServer, needle: &str, count: usize) {
    t.wait_until(Duration::from_secs(8), |_| {
        server.requests_matching(needle).len() >= count
    });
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
fn ticker_click_opens_centred_popup_with_current_symbol_selected_and_esc_restores_focus() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 9);
    t.frame();

    // The single top ticker button shows the active symbol and source.
    let button = t.ensure_node(ids::top_ticker());
    assert_eq!(button.role, Role::Button);
    assert!(button.name.contains("BTCUSD"), "ticker: {}", button.name);

    open_ticker(&mut t);
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.symbol_search_query(), "BTCUSD");
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    assert_eq!(t.app.symbol_search_source(), None);
    assert_eq!(t.app.symbol_search_market(), None);

    // Centred, large overlay panel inside the window over the dimmed chart.
    let modal = t.ensure_node(ids::symbol_search_modal());
    let centre_x = modal.bounds.x + modal.bounds.w * 0.5;
    assert!(
        (centre_x - 720.0).abs() <= 1.0,
        "popup centre x: {centre_x}"
    );
    assert_eq!(modal.bounds.w, 760.0);
    assert!(modal.bounds.x >= 0.0 && modal.bounds.right() <= 1440.0);
    assert!(modal.bounds.y > 0.0 && modal.bounds.bottom() < 900.0);
    let centre_y = modal.bounds.y + modal.bounds.h * 0.5;
    assert!(
        (centre_y - 450.0).abs() < 120.0,
        "popup is roughly centred vertically: {centre_y}"
    );

    // Typing replaces the selected current symbol instead of appending to it.
    t.type_text("x");
    assert_eq!(t.app.symbol_search_query(), "x");
    clear_query(&mut t);
    assert_eq!(t.app.symbol_search_query(), "");
    t.frame();

    // Every one of the seven live sources contributes hits to the default list.
    let rows = t.app.symbol_search_rows().to_vec();
    let hits = all_hits(&rows);
    assert_eq!(hits.len(), TOTAL_FIXTURE_SYMBOLS);
    let venues: BTreeSet<String> = hits.iter().map(|hit| hit.venue.clone()).collect();
    let expected_venues: BTreeSet<String> = EXPECTED_COUNTS
        .iter()
        .map(|(venue, _)| (*venue).to_owned())
        .collect();
    assert_eq!(venues, expected_venues);
    let binance_btc = hits
        .iter()
        .find(|hit| hit.venue == "BINANCE" && hit.ticker == "BTCUSDT")
        .expect("binance BTCUSDT row");
    assert_eq!(binance_btc.description, "BTC / USDT");
    assert_eq!(binance_btc.market, MarketType::Spot);
    let deribit_future = hits
        .iter()
        .find(|hit| hit.venue == "DERIBIT" && hit.ticker == "BTC-27MAR28")
        .expect("deribit dated future row");
    assert_eq!(deribit_future.description, "BTC 27MAR28 Future");
    assert_eq!(deribit_future.market, MarketType::Future);
    let hyperliquid_btc = hits
        .iter()
        .find(|hit| hit.venue == "HYPERLIQUID" && hit.ticker == "BTC")
        .expect("hyperliquid row");
    assert_eq!(hyperliquid_btc.description, "BTC Perpetual");
    assert_eq!(hyperliquid_btc.market, MarketType::Perpetual);

    // Same ticker on two sources is one collapsed group row with a '+N' control.
    let entries = display_entries(&rows);
    assert!(entries.len() < hits.len(), "duplicate tickers are grouped");
    let btc_group = entries
        .iter()
        .find(|entry| entry.ticker() == "BTCUSDT")
        .expect("BTCUSDT group");
    match btc_group {
        DisplayEntry::Group { extra, hits, .. } => {
            assert!(*extra >= 1, "BTCUSDT appears on several sources");
            assert_eq!(hits.len(), extra + 1);
            assert!(hits.iter().any(|hit| hit.venue == "BINANCE"));
            assert!(hits.iter().any(|hit| hit.venue == "BYBIT"));
        }
        DisplayEntry::Hit(_) => panic!("BTCUSDT must be a group"),
    }
    let visible_group_row = entries
        .iter()
        .position(|entry| matches!(entry, DisplayEntry::Group { .. }))
        .expect("a grouped ticker in the visible list");
    let DisplayEntry::Group { extra, .. } = &entries[visible_group_row] else {
        panic!("expected group");
    };
    assert!(visible_group_row < 15, "group at row {visible_group_row}");
    let _ = group_toggle_center(&t, visible_group_row, &format!("+{extra}"));

    // The list is virtualized: only the visible window (+ overscan) is realized.
    let list = t.ensure_node(ids::symbol_search_list());
    assert!(
        list.children.len() < entries.len(),
        "realized {} of {} rows",
        list.children.len(),
        entries.len()
    );
    assert!(
        list.children.len() >= 8,
        "visible rows: {}",
        list.children.len()
    );
    let paint = painted_text(&t);
    for needle in [
        "Search symbols",
        "Clear",
        "Crypto",
        "All sources",
        "All types",
        "All exchanges",
        "Spot",
        "Binance",
        "Bybit",
        "Coinbase",
        "+1",
    ] {
        assert!(paint.contains(needle), "missing {needle:?} in: {paint}");
    }
    let text = t.semantics_text();
    for needle in [
        "Search symbols",
        "All sources",
        "All types",
        "All exchanges",
        "symbols | 7 sources",
        "Up/Down Navigate",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in: {text}");
    }
    assert!(t.app.symbol_search_summary().contains("7 sources"));

    // Live filtering: a query reveals Deribit/Hyperliquid hits and their descriptions.
    t.set_text_input(ids::symbol_search_input(), "xaaa");
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 7, "XAAA across seven sources: {hits:?}");
    let paint = painted_text(&t);
    for needle in [
        "USDC Perpetual",
        "XAAA  Perpetual",
        "Perp",
        "Spot",
        "Deribit",
        "Hyperliquid",
    ] {
        assert!(paint.contains(needle), "missing {needle:?} in: {paint}");
    }

    // Escape closes on the first press even after typing (TextCancelled path) and restores
    // focus to the ticker button that opened the popup.
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert!(t.node(ids::symbol_search_modal()).is_none());
    assert_eq!(t.app.focused_widget(), Some(ids::top_ticker()));
}

#[test]
fn typing_on_focused_chart_opens_popup_seeded_and_results_update_live_exact_first() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 9);
    t.frame();

    // Click the chart body: keyboard focus is no longer on any field.
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    t.click_at(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    assert_eq!(t.app.focused_widget(), None);

    // Ctrl/Alt held must not open the popup from typing.
    t.events.push(InputEvent::ModifiersChanged(ctrl()));
    t.events.push(InputEvent::TextInput(String::from("b")));
    t.frame();
    t.frame();
    assert!(!t.app.symbol_search_open());
    t.events
        .push(InputEvent::ModifiersChanged(Modifiers::NONE.with_alt()));
    t.events.push(InputEvent::TextInput(String::from("b")));
    t.frame();
    t.frame();
    assert!(!t.app.symbol_search_open());
    t.events.push(InputEvent::ModifiersChanged(Modifiers::NONE));

    // First printable character opens the popup seeded with that character.
    t.events.push(InputEvent::TextInput(String::from("b")));
    t.frame();
    t.frame();
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.symbol_search_query(), "b");
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    assert_eq!(
        t.node(ids::symbol_search_input())
            .and_then(|node| node.value.clone()),
        Some(String::from("b"))
    );
    let hits = all_hits(t.app.symbol_search_rows());
    assert!(hits.iter().any(|hit| hit.ticker == "BTCUSDT"));
    assert!(hits.iter().any(|hit| hit.ticker == "BTC-USD"));
    assert!(
        hits.iter()
            .all(|hit| hit.ticker.to_ascii_lowercase().contains('b')
                || hit.description.to_ascii_lowercase().contains('b'))
    );
    assert!(
        hits.iter().any(|hit| hit.ticker == "XBBBUSDT"),
        "base/description/symbol contains matches are included"
    );

    // Complete exact ticker: only exact matches remain and both sources rank first.
    t.type_text("tcusdt");
    assert_eq!(t.app.symbol_search_query(), "btcusdt");
    let entries = display_entries(t.app.symbol_search_rows());
    let hits = all_hits(t.app.symbol_search_rows());
    let top: Vec<(&str, &str)> = hits
        .iter()
        .take(3)
        .map(|hit| (hit.venue.as_str(), hit.ticker.as_str()))
        .collect();
    assert_eq!(
        top,
        vec![
            ("BINANCE", "BTCUSDT"),
            ("BYBIT", "BTCUSDT"),
            ("OKX", "BTC-USDT"),
        ],
        "exact matches rank first"
    );
    assert!(
        hits.len() > 3,
        "bounded typo/prefix matches follow exact hits"
    );
    assert!(matches!(
        entries.first(),
        Some(DisplayEntry::Group { ticker, extra: 2, .. }) if ticker == "BTCUSDT"
    ));
    assert!(entries.len() < hits.len(), "same-ticker hits are grouped");

    // Exact matches rank before prefix and contains matches; separators are ignored.
    t.set_text_input(ids::symbol_search_input(), "btc");
    let hits = all_hits(t.app.symbol_search_rows());
    let position = |ticker: &str, venue: &str| {
        hits.iter()
            .position(|hit| hit.ticker == ticker && hit.venue == venue)
            .unwrap_or_else(|| panic!("{venue}:{ticker} in hits"))
    };
    assert!(
        position("BTCUSDT", "BINANCE") < position("XDDDBTC", "BINANCE"),
        "exact ranks before contains"
    );
    assert_eq!(
        hits[0].ticker, "BTC",
        "shortest exact match is Hyperliquid BTC"
    );
    let binance = hits
        .iter()
        .find(|hit| hit.venue == "BINANCE" && hit.ticker == "BTCUSDT")
        .expect("binance BTCUSDT hit");
    assert_eq!(binance.symbol_highlights, vec![(0, 3)]);
    for query in ["btc/usdt", "btc-usdt"] {
        t.set_text_input(ids::symbol_search_input(), query);
        let hits = all_hits(t.app.symbol_search_rows());
        let top: Vec<(&str, &str)> = hits
            .iter()
            .take(3)
            .map(|hit| (hit.venue.as_str(), hit.ticker.as_str()))
            .collect();
        assert_eq!(
            top,
            vec![
                ("BINANCE", "BTCUSDT"),
                ("BYBIT", "BTCUSDT"),
                ("OKX", "BTC-USDT"),
            ],
            "query {query}"
        );
        let paint = painted_text(&t);
        assert!(
            paint.contains("BTCUSDT"),
            "highlighted ticker painted: {paint}"
        );
    }

    // Descriptions are searchable: "future" finds only Deribit dated futures.
    t.set_text_input(ids::symbol_search_input(), "future");
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .all(|hit| hit.venue == "DERIBIT" && hit.market == MarketType::Future)
    );
    assert!(hits.iter().any(|hit| hit.ticker == "BTC-27MAR28"));
    assert!(hits.iter().any(|hit| hit.ticker == "XBBB_USDC-25DEC28"));
    assert!(
        hits.iter()
            .any(|hit| !hit.description_highlights.is_empty()),
        "description matches are highlighted"
    );

    // A query without matches shows the empty state honestly and keeps the pane unchanged.
    t.set_text_input(ids::symbol_search_input(), "zzzzzz");
    assert!(t.app.symbol_search_rows().is_empty());
    let text = t.semantics_text();
    assert!(text.contains("No matching symbols"), "{text}");
    assert!(text.contains("0 matches"), "{text}");
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));
    assert_eq!(t.app.pane_venue(0), Some("DEMO"));
}

#[test]
fn category_source_type_and_exchange_filters_expose_only_loaded_values() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 9);
    open_ticker(&mut t);
    clear_query(&mut t);

    // Category chip (Crypto) with X clear; exchange-type dropdown (CEX/DEX).
    let text = t.semantics_text();
    assert!(text.contains("Crypto"), "category chip: {text}");
    assert!(t.node(ids::symbol_search_category_clear()).is_none());
    t.click_id(ids::symbol_search_category());
    assert!(t.node(ids::symbol_search_category_clear()).is_some());
    t.click_id(ids::symbol_search_category_clear());
    assert!(t.node(ids::symbol_search_category_clear()).is_none());

    // Type dropdown: All types, Spot, Perp, Future (only types present in loaded catalogs).
    t.choose_dropdown(ids::symbol_search_market(), 3);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Future));
    let hits = all_hits(t.app.symbol_search_rows());
    assert!(hits.len() >= 2, "Deribit dated futures");
    assert!(
        hits.iter()
            .all(|hit| hit.venue == "DERIBIT" && hit.market == MarketType::Future)
    );
    let paint = painted_text(&t);
    assert!(paint.contains("Future") && paint.contains("BTC 27MAR28 Future"));

    // Source filter order comes from available_sources (sorted venue codes):
    // 1 Binance, 2 Bybit, 3 Coinbase, 4 Deribit, 5 Hyperliquid, 6 Kraken, 7 OKX.
    t.choose_dropdown(ids::symbol_search_source(), 4);
    assert_eq!(t.app.symbol_search_source(), Some("DERIBIT"));
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Future));
    assert_eq!(
        all_hits(t.app.symbol_search_rows()).len(),
        2,
        "two active dated futures; options are excluded"
    );

    // For Deribit the market filter now lists only All types, Perp, Future.
    t.choose_dropdown(ids::symbol_search_market(), 1);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Perpetual));
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 4);
    assert!(
        hits.iter()
            .all(|hit| hit.market == MarketType::Perpetual && hit.venue == "DERIBIT")
    );
    let tickers: Vec<&str> = hits.iter().map(|hit| hit.ticker.as_str()).collect();
    assert!(tickers.contains(&"BTC-PERPETUAL"));
    assert!(tickers.contains(&"SOL_USDC-PERPETUAL"));

    // With all sources selected, exchange type DEX offers only Hyperliquid.
    t.choose_dropdown(ids::symbol_search_source(), 0);
    t.choose_dropdown(ids::symbol_search_exchange_type(), 2);
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 5);
    assert!(hits.iter().all(|hit| hit.venue == "HYPERLIQUID"));
    t.choose_dropdown(ids::symbol_search_exchange_type(), 0);
    t.choose_dropdown(ids::symbol_search_market(), 0);

    // Switching to Binance (spot only) clamps the market filter back to All types.
    t.choose_dropdown(ids::symbol_search_source(), 1);
    assert_eq!(t.app.symbol_search_source(), Some("BINANCE"));
    assert_eq!(
        t.app.symbol_search_market(),
        None,
        "Perp filter clamps on Binance"
    );
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 9);
    assert!(
        hits.iter()
            .all(|hit| hit.venue == "BINANCE" && hit.market == MarketType::Spot)
    );
    let text = t.semantics_text();
    assert!(text.contains("9 symbols | 1 source"), "{text}");
    assert!(
        !text.contains("Deribit"),
        "Deribit rows filtered out: {text}"
    );

    // Back to all sources restores the complete combined list.
    t.choose_dropdown(ids::symbol_search_source(), 0);
    assert_eq!(t.app.symbol_search_source(), None);
    assert_eq!(
        all_hits(t.app.symbol_search_rows()).len(),
        TOTAL_FIXTURE_SYMBOLS
    );

    // Combining source + market + query: Hyperliquid perpetuals containing "btc".
    t.choose_dropdown(ids::symbol_search_source(), 5);
    assert_eq!(t.app.symbol_search_source(), Some("HYPERLIQUID"));
    t.choose_dropdown(ids::symbol_search_market(), 1);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Perpetual));
    assert_eq!(all_hits(t.app.symbol_search_rows()).len(), 5);
    t.set_text_input(ids::symbol_search_input(), "btc");
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].ticker, "BTC");
    assert_eq!(hits[0].description, "BTC Perpetual");
    assert!(
        t.semantics_text()
            .contains("1 match | 1 of 5 symbols | 1 source")
    );

    // Query and filter changes reset the selection to the first row.
    t.choose_dropdown(ids::symbol_search_source(), 0);
    t.choose_dropdown(ids::symbol_search_market(), 0);
    assert_eq!(t.app.symbol_search_market(), None);
    t.set_text_input(ids::symbol_search_input(), "xaaa");
    assert_eq!(all_hits(t.app.symbol_search_rows()).len(), 7);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 2);
    t.set_text_input(ids::symbol_search_input(), "eth");
    assert_eq!(t.app.symbol_search_selected(), 0);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 1);
    t.choose_dropdown(ids::symbol_search_source(), 7);
    assert_eq!(t.app.symbol_search_selected(), 0);
    assert_eq!(t.app.symbol_search_source(), Some("OKX"));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
}

#[test]
fn group_expansion_keyboard_navigation_enter_and_click_load_exact_venue() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 9);
    open_ticker(&mut t);
    clear_query(&mut t);

    // Exact query puts the same-ticker group in the first visible row with '+N'.
    t.set_text_input(ids::symbol_search_input(), "xaaausdt");
    let entries = display_entries(t.app.symbol_search_rows());
    assert_eq!(entries.len(), 4, "XAAAUSDT group plus three other matches");
    let group = match &entries[0] {
        DisplayEntry::Group {
            ticker,
            extra,
            hits,
            ..
        } if *extra == 2 => {
            assert_eq!(ticker, "XAAAUSDT");
            hits.clone()
        }
        _ => panic!("XAAAUSDT must be a group with two extra sources"),
    };
    assert_eq!(group[0].venue, "BINANCE");
    assert_eq!(group[1].venue, "BYBIT");

    // Clicking '+N' toggles expansion without closing the popup, listing every source.
    let (tx, ty) = group_toggle_center(&t, 0, "+2");
    t.click_at(tx, ty);
    t.frame();
    assert!(t.app.symbol_search_open(), "+N must not close the popup");
    let expanded = display_entries(t.app.symbol_search_rows());
    assert_eq!(expanded.len(), 7);
    assert!(matches!(
        &expanded[0],
        DisplayEntry::Group { ticker, extra: 2, expanded: true, .. } if ticker == "XAAAUSDT"
    ));
    assert_eq!(expanded[1].first().venue, "BINANCE");
    assert_eq!(expanded[2].first().venue, "BYBIT");

    // Arrow keys move through the expanded source rows; PageUp/PageDown clamp.
    t.key(Key::Up);
    assert_eq!(t.app.symbol_search_selected(), 0);
    t.key(Key::PageDown);
    assert_eq!(t.app.symbol_search_selected(), 6, "page clamps to last row");
    for _ in 0..4 {
        t.key(Key::Up);
    }
    assert_eq!(t.app.symbol_search_selected(), 2, "Bybit source row");
    t.frame();
    let selected_item = t.ensure_node(ids::symbol_search_list().child("item#2"));
    assert!(selected_item.state.contains(StateFlags::SELECTED));

    // Enter loads the exact venue + symbol from the expanded group row in one undoable edit.
    let undo_before = t.app.undo_depth();
    t.key(Key::Enter);
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BYBIT"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    assert_eq!(t.app.undo_depth(), undo_before + 1);
    wait_request_count(&mut t, &server, "/v5/market/kline", 1);
    let bybit_klines = server.requests_matching("/v5/market/kline");
    assert_eq!(
        bybit_klines.len(),
        1,
        "one history request: {bybit_klines:?}"
    );
    assert!(bybit_klines[0].contains("symbol=XAAAUSDT"));

    // The switch was one undoable edit; undo restores the demo pane.
    t.key_mods(Key::Char('z'), ctrl());
    assert_eq!(t.app.pane_venue(0), Some("DEMO"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));

    // Collapsing back with '-N' keeps the popup open; clicking the Binance source loads Binance.
    open_ticker(&mut t);
    clear_query(&mut t);
    t.set_text_input(ids::symbol_search_input(), "xaaausdt");
    let (tx, ty) = group_toggle_center(&t, 0, "+2");
    t.click_at(tx, ty);
    t.frame();
    assert!(t.app.symbol_search_open());
    assert_eq!(display_entries(t.app.symbol_search_rows()).len(), 7);
    let (tx, ty) = group_toggle_center(&t, 0, "-2");
    t.click_at(tx, ty);
    t.frame();
    assert!(t.app.symbol_search_open(), "-N must not close the popup");
    assert_eq!(
        display_entries(t.app.symbol_search_rows()).len(),
        4,
        "collapsed again"
    );
    // Re-expand and click the Binance source row directly.
    let (tx, ty) = group_toggle_center(&t, 0, "+2");
    t.click_at(tx, ty);
    t.frame();
    let binance_item = t.ensure_node(ids::symbol_search_list().child("item#1"));
    t.click_at(
        binance_item.bounds.x + 120.0,
        binance_item.bounds.y + binance_item.bounds.h * 0.5,
    );
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    wait_request_count(&mut t, &server, "/api/v3/klines", 1);
}
#[test]
fn mouse_hover_selects_click_loads_and_wheel_scrolls_full_virtualized_catalog() {
    let root = TestRoot::new();
    let mut entries: Vec<(String, String, &str)> =
        vec![(String::from("BTCUSDT"), String::from("BTC"), "USDT")];
    for index in 0..119 {
        entries.push((
            format!("SYM{index:03}USDT"),
            format!("SYM{index:03}"),
            "USDT",
        ));
    }
    let refs: Vec<(&str, &str, &str)> = entries
        .iter()
        .map(|(symbol, base, quote)| (symbol.as_str(), base.as_str(), *quote))
        .collect();
    let payload = binance_payload(&refs);
    let server = SearchServer::with_binance(&payload);
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 120);
    open_ticker(&mut t);
    clear_query(&mut t);

    // No 30-row cap: the popup exposes the whole catalog (120 Binance + 29 others).
    let total = 120 + (TOTAL_FIXTURE_SYMBOLS - 9);
    let rows = t.app.symbol_search_rows().to_vec();
    let display = display_entries(&rows);
    assert_eq!(
        all_hits(&rows).len(),
        total,
        "full combined catalog without cap"
    );
    assert!(display.len() < total, "same-ticker hits grouped");
    assert!(
        display[0].ticker().contains("BTC"),
        "first hit: {}",
        display[0].ticker()
    );
    assert!(
        display.iter().any(|entry| entry.ticker() == "SYM000USDT"),
        "complete catalog includes SYM000USDT"
    );

    let list = t.ensure_node(ids::symbol_search_list());
    let realized = list.children.len();
    assert!(
        (8..20).contains(&realized),
        "virtualized realized rows: {realized} of {}",
        display.len()
    );
    assert!(t.node(ids::symbol_search_list().child("item#0")).is_some());
    assert!(t.node(ids::symbol_search_list().child("item#40")).is_none());

    // Mouse wheel over the list scrolls the virtual list inside the modal.
    let row_h = ochart::state::SYMBOL_SEARCH_ROW_HEIGHT;
    assert_eq!(row_h, 44.0);
    let cx = list.bounds.x + list.bounds.w * 0.5;
    let cy = list.bounds.y + 60.0;
    t.wheel_event(cx, cy, -8.0 * row_h);
    t.frame();
    t.frame();
    assert!(
        t.node(ids::symbol_search_list().child("item#0")).is_none(),
        "list scrolled past the first rows"
    );
    assert!(
        t.node(ids::symbol_search_list().child("item#8")).is_some(),
        "first visible row after an 8-row scroll is realized"
    );
    assert!(
        t.node(ids::symbol_search_list().child("item#10")).is_some(),
        "rows around the new window are realized"
    );

    // Hover moves the selection to the row under the pointer (absolute row 10).
    let hover_y = list.bounds.y + (2.0 * row_h + row_h * 0.5);
    t.mouse_move(cx, hover_y);
    t.frame();
    t.frame();
    assert_eq!(t.app.symbol_search_selected(), 10);
    let item = t.ensure_node(ids::symbol_search_list().child("item#10"));
    assert!(
        item.state.contains(StateFlags::SELECTED),
        "hover selects row 10"
    );
    let expected = display[10].first().clone();

    // Clicking the hovered row loads that exact venue + ticker and closes the popup.
    t.click_at(cx, hover_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some(expected.venue.as_str()));
    assert_eq!(t.app.pane_symbol(0), Some(expected.ticker.as_str()));
    t.wait_until(Duration::from_secs(8), |_| {
        server
            .requests()
            .iter()
            .any(|target| target.contains(&format!("symbol={}", expected.ticker)))
    });
}

#[test]
fn palette_command_and_shortcut_open_popup_while_ctrl_k_palette_still_works() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 200);
    t.frame();

    // Ctrl+K still opens the command palette; "search symbol" finds the new command.
    t.key_mods(Key::Char('k'), ctrl());
    assert!(t.output().palette_open);
    t.type_text("search symbol");
    let text = t.semantics_text();
    assert!(text.contains("Search symbol..."), "palette result: {text}");
    t.key(Key::Enter);
    t.frame();
    assert!(!t.output().palette_open);
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());

    // Ctrl+Shift+S opens the same popup directly.
    t.key_mods(Key::Char('s'), ctrl_shift());
    t.frame();
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());

    // Running the command programmatically opens it too.
    assert!(t.app.run_command(CMD_SEARCH_SYMBOL));
    t.frame();
    assert!(t.app.symbol_search_open());
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
}

#[test]
fn failed_source_notices_are_short_and_do_not_block_other_sources() {
    let root = TestRoot::new();
    let server = SearchServer::with_kraken_failure();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    t.wait_until(Duration::from_secs(12), |t| {
        t.app.symbol_catalog("KRAKEN").is_some_and(|catalog| {
            *catalog.status() == CatalogStatus::Failed("x".to_owned())
                || matches!(catalog.status(), CatalogStatus::Failed(_))
        }) && EXPECTED_COUNTS.iter().all(|(venue, count)| {
            *venue == "KRAKEN"
                || t.app.symbol_catalog(venue).is_some_and(|catalog| {
                    *catalog.status() == CatalogStatus::Ready
                        && catalog.source() == CatalogSource::Live
                        && catalog.symbol_count() == *count
                })
        })
    });
    open_ticker(&mut t);
    clear_query(&mut t);
    let text = t.semantics_text();
    assert!(text.contains("Refresh failed"), "{text}");
    assert!(text.contains("KRAKEN"), "{text}");
    assert!(t.app.symbol_search_summary().contains("1 refresh failed"));
    assert_eq!(
        all_hits(t.app.symbol_search_rows()).len(),
        TOTAL_FIXTURE_SYMBOLS - 3,
        "KRAKEN cached defaults plus other six venues remain searchable"
    );
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
}

#[test]
fn startup_prewarms_every_venue_writes_v3_caches_reloads_without_fetch_and_reads_v1() {
    let root = TestRoot::new();
    let ws = sleep_ws();
    let started = START_TIME_MS;
    let deribit_symbols;
    let hyperliquid_cache;

    // First run: no caches. Startup prewarm fetches all seven venues in the background
    // without any venue selection or typing.
    {
        let server = SearchServer::start();
        let mut t = launch(&root, &server, &ws);
        wait_all_live(&mut t, 9);
        t.frame();
        assert_eq!(server.requests_matching("/api/v3/exchangeInfo").len(), 1);
        assert_eq!(
            server
                .requests_matching("/v5/market/instruments-info")
                .len(),
            2
        );
        assert_eq!(
            server.requests_matching("/api/v5/public/instruments").len(),
            1
        );
        assert_eq!(
            server
                .requests_matching("/api/v3/brokerage/market/products")
                .len(),
            2
        );
        assert_eq!(server.requests_matching("/0/public/AssetPairs").len(), 1);
        assert_eq!(
            server
                .requests_matching("/api/v2/public/get_instruments")
                .len(),
            1
        );
        // Hyperliquid meta discovery is POST /info; the write cache also contains v3 files.
        let workspace = root.workspace_dir();
        for (venue, count) in EXPECTED_COUNTS {
            let path = cache_file_path(&workspace, venue);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{venue} cache: {error}"));
            assert!(
                text.starts_with(&format!("ochart-symbol-cache\tv3\t{venue}\t")),
                "{venue} cache header: {}",
                text.lines().next().unwrap_or_default()
            );
            let (symbols, fetched_at) =
                parse_cache(venue, &text).unwrap_or_else(|error| panic!("{venue}: {error}"));
            assert_eq!(symbols.len(), *count, "{venue} cache count");
            assert_eq!(fetched_at, started);
            assert!(
                symbols
                    .iter()
                    .all(|symbol| !symbol.description().is_empty())
            );
        }
        let deribit_cache =
            std::fs::read_to_string(cache_file_path(&workspace, "DERIBIT")).expect("deribit");
        let (symbols, _) = parse_cache("DERIBIT", &deribit_cache).expect("deribit parses");
        let perp = symbols
            .iter()
            .find(|symbol| symbol.symbol() == "BTC-PERPETUAL")
            .expect("BTC-PERPETUAL cached");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.description(), "BTC Perpetual");
        let future = symbols
            .iter()
            .find(|symbol| symbol.symbol() == "BTC-27MAR28")
            .expect("BTC-27MAR28 cached");
        assert_eq!(future.market_type(), MarketType::Future);
        assert_eq!(future.description(), "BTC 27MAR28 Future");
        deribit_symbols = deribit_symbols_from(t.app.symbol_catalog("DERIBIT").expect("catalog"));
        hyperliquid_cache = std::fs::read_to_string(cache_file_path(&workspace, "HYPERLIQUID"))
            .expect("hyperliquid cache");
    }

    // Second run with fresh v3 caches: all venues load from cache; no discovery request.
    {
        let server = SearchServer::start();
        let mut t = launch(&root, &server, &ws);
        t.frame_n(6);
        assert!(
            server.requests().is_empty(),
            "fresh v3 caches must not fetch: {:?}",
            server.requests()
        );
        for (venue, count) in EXPECTED_COUNTS {
            let catalog = t.app.symbol_catalog(venue).expect("catalog");
            assert_eq!(catalog.source(), CatalogSource::Cache, "{venue}");
            assert_eq!(*catalog.status(), CatalogStatus::Ready, "{venue}");
            assert_eq!(catalog.symbol_count(), *count, "{venue}");
        }
        let deribit = t.app.symbol_catalog("DERIBIT").expect("deribit");
        let perp = deribit
            .symbols()
            .iter()
            .find(|symbol| symbol.symbol() == "BTC-PERPETUAL")
            .expect("perp");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.description(), "BTC Perpetual");
    }

    // Third run: a legacy v1 cache still loads (metadata upgraded from the adapter) and a v3
    // file with an unknown market type is quarantined like any other corrupt cache.
    {
        let workspace = root.workspace_dir();
        let mut v1 = format!("ochart-symbol-cache\tv1\tDERIBIT\t{started}\n");
        for symbol in &deribit_symbols {
            v1.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                symbol.symbol(),
                symbol.venue_symbol(),
                symbol.display_name(),
                symbol.base(),
                symbol.quote()
            ));
        }
        std::fs::write(cache_file_path(&workspace, "DERIBIT"), v1).expect("write v1 cache");
        let corrupt = hyperliquid_cache.replacen("\tperp\t", "\toption\t", 1);
        assert_ne!(corrupt, hyperliquid_cache, "v3 cache carries perp fields");
        std::fs::write(cache_file_path(&workspace, "HYPERLIQUID"), corrupt)
            .expect("write corrupt v3 cache");

        let server = SearchServer::start();
        let mut t = launch(&root, &server, &ws);
        t.frame_n(4);
        assert!(
            server
                .requests_matching("/api/v2/public/get_instruments")
                .is_empty(),
            "v1 Deribit cache needs no fetch"
        );
        let deribit = t.app.symbol_catalog("DERIBIT").expect("deribit catalog");
        assert_eq!(deribit.source(), CatalogSource::Cache);
        assert_eq!(deribit.symbol_count(), deribit_symbols.len());
        let perp = deribit
            .symbols()
            .iter()
            .find(|symbol| symbol.symbol() == "BTC-PERPETUAL")
            .expect("perp");
        assert_eq!(perp.market_type(), MarketType::Perpetual);
        assert_eq!(perp.description(), "BTC Perpetual");
        let future = deribit
            .symbols()
            .iter()
            .find(|symbol| symbol.symbol() == "BTC-27MAR28")
            .expect("future");
        assert_eq!(future.market_type(), MarketType::Future);
        assert_eq!(future.description(), "BTC 27MAR28 Future");

        let warnings = t.app.load_warnings().join("\n");
        assert!(
            warnings.contains("Symbol catalog cache for HYPERLIQUID was corrupt"),
            "corrupt v3 cache warning: {warnings}"
        );
        assert!(
            workspace.join("symbols-hyperliquid.cache.corrupt").exists(),
            "corrupt v3 cache quarantined"
        );
        // With the corrupt cache quarantined the startup prewarm refetches Hyperliquid.
        t.wait_until(Duration::from_secs(12), |t| {
            t.app.symbol_catalog("HYPERLIQUID").is_some_and(|catalog| {
                catalog.source() == CatalogSource::Live && catalog.symbol_count() == 5
            })
        });
        assert_eq!(
            server.requests_matching("/info").len(),
            1,
            "refetched missing Hyperliquid catalog once"
        );
    }
}

fn deribit_symbols_from(
    catalog: &ochart::symbol_catalog::VenueCatalog,
) -> Vec<ochart_adapters::CanonicalSymbol> {
    catalog.symbols().to_vec()
}

#[test]
fn closing_popup_via_x_scrim_or_esc_never_leaks_raw_input_into_chart() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 9);
    t.frame();

    // Arm a one-click drawing tool on the demo chart (rail_tool(3) = HorizontalLine).
    t.click_id(ids::rail_tool(3));
    assert_eq!(
        t.app.pane_chart(0).expect("chart").drawing_tool,
        DrawingTool::HorizontalLine
    );

    let assert_chart_untouched = |t: &TestApp| {
        let chart = t.app.pane_chart(0).expect("chart");
        assert!(
            chart.drawings.is_empty(),
            "closing the popup must not place a drawing: {:?}",
            chart.drawings
        );
        assert_eq!(
            chart.drawing_tool,
            DrawingTool::HorizontalLine,
            "closing the popup must not reset the armed drawing tool"
        );
        assert_eq!(t.app.undo_depth(), 0, "no undo entry may be recorded");
    };

    // (a) Scrim click outside the modal over the chart.
    open_ticker(&mut t);
    assert!(!t.app.symbol_search_rows().is_empty());
    let modal = t.ensure_node(ids::symbol_search_modal());
    let scrim_x = (modal.bounds.x * 0.5).max(10.0);
    let scrim_y = modal.bounds.y + modal.bounds.h * 0.35;
    assert!(
        scrim_x < modal.bounds.x && scrim_x > 50.0,
        "scrim point {scrim_x} lies over the chart left of the modal"
    );
    t.click_at(scrim_x, scrim_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (b) Modal close (X) button in the header's top-right corner.
    open_ticker(&mut t);
    let modal = t.ensure_node(ids::symbol_search_modal());
    let close_x = modal.bounds.x + modal.bounds.w - 26.0;
    let close_y = modal.bounds.y + 26.0;
    t.click_at(close_x, close_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (c) Escape with keyboard focus on the Source dropdown.
    open_ticker(&mut t);
    for _ in 0..3 {
        t.key(Key::Tab);
    }
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_source()));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (d) Escape with keyboard focus on the results list
    // (input -> Clear -> Crypto chip -> Source -> Type -> Exchange type -> list).
    open_ticker(&mut t);
    for _ in 0..6 {
        t.key(Key::Tab);
    }
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_list()));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (e) Two horizontal panes: scrim-clicking over the other pane's chart while the armed
    // tool belongs to the active pane must not switch panes or draw anywhere.
    assert!(t.app.run_command(CMD_LAYOUT_HORIZONTAL));
    t.wait_ready();
    assert_eq!(t.app.visible_pane_count(), 2);
    assert_eq!(t.app.active_pane_index(), 0);
    assert_eq!(
        t.app.pane_chart(0).expect("chart").drawing_tool,
        DrawingTool::HorizontalLine
    );
    let pane1 = t.app.pane_chart_rect(1).expect("pane 1 rect");
    let undo_before = t.app.undo_depth();
    open_ticker(&mut t);
    let modal = t.ensure_node(ids::symbol_search_modal());
    let far_x = pane1.right() - 12.0;
    let far_y = pane1.y + pane1.h * 0.5;
    assert!(
        far_x > modal.bounds.right() + 10.0,
        "click point {far_x} lies on the scrim right of the modal (right edge {})",
        modal.bounds.right()
    );
    t.click_at(far_x, far_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(
        t.app.active_pane_index(),
        0,
        "scrim click must not activate the pane behind the popup"
    );
    assert!(t.app.pane_chart(0).expect("chart 0").drawings.is_empty());
    assert!(t.app.pane_chart(1).expect("chart 1").drawings.is_empty());
    assert_eq!(
        t.app.undo_depth(),
        undo_before,
        "scrim click must not add an undo entry"
    );
    assert_eq!(
        t.app.pane_chart(0).expect("chart").drawing_tool,
        DrawingTool::HorizontalLine
    );
}

#[test]
fn popup_opens_and_filters_tens_of_thousands_of_symbols_within_budget() {
    let root = TestRoot::new();
    // Seed the v3 cache directly so startup prewarm is deterministic even in debug builds;
    // 20,000 synthetic Binance instruments plus the other six venues' fixtures exceed 20k.
    let symbols: Vec<ochart_adapters::CanonicalSymbol> = (0..19_999)
        .map(|index| {
            let symbol = format!("SYM{index:05}USDT");
            let display = format!("SYM{index:05}/USDT");
            ochart_adapters::CanonicalSymbol::new_with_metadata(
                "BINANCE",
                &symbol,
                &symbol,
                &display,
                format!("SYM{index:05}"),
                "USDT",
                format!("SYM{index:05} / USDT"),
                MarketType::Spot,
            )
            .expect("synthetic symbol")
        })
        .collect();
    std::fs::create_dir_all(root.workspace_dir()).expect("create workspace dir");
    std::fs::write(
        cache_file_path(&root.workspace_dir(), "BINANCE"),
        ochart::symbol_catalog::format_cache("BINANCE", &symbols, START_TIME_MS),
    )
    .expect("write seeded v3 cache");
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let binance_ready = t.app.symbol_catalog("BINANCE").is_some_and(|catalog| {
            matches!(catalog.status(), CatalogStatus::Ready) && catalog.symbol_count() == 19_999
        });
        let others_ready = EXPECTED_COUNTS.iter().all(|(venue, count)| {
            *venue == "BINANCE"
                || t.app.symbol_catalog(venue).is_some_and(|catalog| {
                    *catalog.status() == CatalogStatus::Ready
                        && catalog.source() == CatalogSource::Live
                        && catalog.symbol_count() == *count
                })
        });
        if (binance_ready && others_ready) || Instant::now() >= deadline {
            if !(binance_ready && others_ready) {
                let status = EXPECTED_COUNTS
                    .iter()
                    .map(|(venue, count)| {
                        let catalog = t.app.symbol_catalog(venue);
                        format!(
                            "{venue}:{count}={:?}/{:?}/{}",
                            catalog.map(|c| c.source()),
                            catalog.map(|c| c.status()),
                            catalog.map_or(0, |c| c.symbol_count())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!(
                    "PERF STATUS binance_ready={binance_ready} others_ready={others_ready} {status}"
                );
            }
            break;
        }
        t.frame();
    }
    t.frame();

    let budget_ms: u128 = if cfg!(debug_assertions) { 1000 } else { 100 };
    let requests_before = server.requests().len();
    let start = Instant::now();
    open_ticker(&mut t);
    let open_ms = start.elapsed().as_millis();
    assert!(t.app.symbol_search_open());
    assert!(
        open_ms < budget_ms,
        "popup opened in {open_ms} ms across 20,000+ symbols (budget {budget_ms} ms)"
    );
    assert_eq!(
        server.requests().len(),
        requests_before,
        "opening the popup performs no network or IO on the UI thread"
    );
    clear_query(&mut t);
    assert_eq!(
        all_hits(t.app.symbol_search_rows()).len(),
        19_999 + (TOTAL_FIXTURE_SYMBOLS - 9)
    );

    for query in ["SYM0123", "SYM02999", "SYM0100", "SYM00001USDT"] {
        let start = Instant::now();
        t.set_text_input(ids::symbol_search_input(), query);
        let elapsed_ms = start.elapsed().as_millis();
        assert!(
            elapsed_ms < budget_ms,
            "query {query} filtered in {elapsed_ms} ms across 20,000+ symbols (budget {budget_ms} ms)"
        );
        assert_eq!(
            server.requests().len(),
            requests_before,
            "local filtering performs no network requests"
        );
        assert!(!t.app.symbol_search_rows().is_empty(), "query {query}");
        let list = t.ensure_node(ids::symbol_search_list());
        assert!(
            list.children.len() < 40,
            "virtual list realized only {} rows",
            list.children.len()
        );
    }
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
}
#[test]
fn full_identity_labels_filter_and_selection_never_collide_spot_perp_future() {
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
    // Core identity fields match BinanceAdapter::canonical_symbol so load_cached_catalogs
    // validates all three rows; market metadata and description distinguish them.
    let perp = CanonicalSymbol::new_with_metadata(
        "BINANCE",
        "BTCUSDT",
        "BTCUSDT",
        "BTC/USDT",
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
        "BTC/USDT",
        "BTC",
        "USDT",
        "BTC 27MAR26 Future",
        MarketType::Future,
        Some(expiry),
        ContractStyle::Linear,
        VolumeUnit::BaseAsset,
        None,
    )
    .expect("future");
    // Seed a v3 cache so all three BINANCE BTCUSDT identities coexist while the other
    // six venues load their fixture catalogs from the local mock server.
    std::fs::write(
        cache_file_path(&root.workspace_dir(), "BINANCE"),
        format_cache("BINANCE", &[spot, perp, future], START_TIME_MS),
    )
    .expect("write seeded v3 cache");

    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    t.wait_until(Duration::from_secs(12), |t| {
        EXPECTED_COUNTS.iter().all(|(venue, count)| {
            *venue == "BINANCE"
                || t.app.symbol_catalog(venue).is_some_and(|catalog| {
                    catalog.source() == CatalogSource::Live && catalog.symbol_count() == *count
                })
        })
    });
    assert_eq!(
        t.app
            .symbol_catalog("BINANCE")
            .expect("binance")
            .symbol_count(),
        3
    );

    open_ticker(&mut t);
    clear_query(&mut t);
    t.set_text_input(ids::symbol_search_input(), "binance:btcusdt");
    let hits = all_hits(t.app.symbol_search_rows());
    assert_eq!(
        hits.len(),
        3,
        "spot, perp and dated future are distinct rows"
    );
    let paint = painted_text(&t);
    for needle in ["Spot", "Perp", "Future", "2026-03-27", "Binance"] {
        assert!(paint.contains(needle), "missing {needle:?} in: {paint}");
    }
    clear_query(&mut t);

    // Source-scoped market-type dropdown offers only the types present in that catalog:
    // BINANCE has all three, HYPERLIQUID only Perp.
    t.choose_dropdown(ids::symbol_search_source(), 1);
    assert_eq!(t.app.symbol_search_source(), Some("BINANCE"));
    t.click_id(ids::symbol_search_market());
    for index in [1, 2, 3] {
        assert!(
            t.node(ids::symbol_search_market().child(&format!("option#{index}")))
                .is_some(),
            "Binance offers market option #{index}"
        );
    }
    assert!(
        t.node(ids::symbol_search_market().child("option#4"))
            .is_none(),
        "no fourth market type"
    );
    t.click_id(ids::symbol_search_market().child("option#3"));
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Future));
    assert_eq!(all_hits(t.app.symbol_search_rows()).len(), 1);
    t.choose_dropdown(ids::symbol_search_market(), 0);
    assert_eq!(t.app.symbol_search_market(), None);

    t.choose_dropdown(ids::symbol_search_source(), 5);
    assert_eq!(t.app.symbol_search_source(), Some("HYPERLIQUID"));
    t.click_id(ids::symbol_search_market());
    assert!(
        t.node(ids::symbol_search_market().child("option#1"))
            .is_some()
    );
    assert!(
        t.node(ids::symbol_search_market().child("option#2"))
            .is_none(),
        "Hyperliquid offers no Spot/Future type"
    );
    t.click_id(ids::symbol_search_market().child("option#1"));
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Perpetual));
    t.choose_dropdown(ids::symbol_search_market(), 0);
    t.choose_dropdown(ids::symbol_search_source(), 0);

    t.set_text_input(ids::symbol_search_input(), "binance:btcusdt");

    // Activating each identity sets full pane identity and updates visible labels without
    // colliding on the shared BTCUSDT ticker.
    let row_for = |t: &TestApp, market: MarketType| -> usize {
        t.app
            .symbol_search_rows()
            .iter()
            .position(|row| {
                row.primary_hit()
                    .is_some_and(|hit| hit.symbol.market_type() == market)
            })
            .unwrap_or_else(|| panic!("no {market:?} row in symbol search"))
    };

    let perp_row = row_for(&t, MarketType::Perpetual);
    t.click_id(ids::symbol_search_list().child(&format!("item#{perp_row}")));
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(
        t.ensure_node(ids::top_ticker()).name,
        "BINANCE: BTCUSDT Perp"
    );
    assert_eq!(t.ensure_node(ids::pane_symbol(0)).name, "BTCUSDT Perp");

    open_ticker(&mut t);
    clear_query(&mut t);
    t.set_text_input(ids::symbol_search_input(), "binance:btcusdt");
    let spot_row = row_for(&t, MarketType::Spot);
    t.click_id(ids::symbol_search_list().child(&format!("item#{spot_row}")));
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(t.ensure_node(ids::top_ticker()).name, "BINANCE: BTCUSDT");
    assert_eq!(t.ensure_node(ids::pane_symbol(0)).name, "BTCUSDT");

    open_ticker(&mut t);
    clear_query(&mut t);
    t.set_text_input(ids::symbol_search_input(), "binance:btcusdt");
    let future_row = row_for(&t, MarketType::Future);
    t.click_id(ids::symbol_search_list().child(&format!("item#{future_row}")));
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(
        t.ensure_node(ids::top_ticker()).name,
        "BINANCE: BTCUSDT Future (2026-03-27)"
    );
    assert_eq!(
        t.ensure_node(ids::pane_symbol(0)).name,
        "BTCUSDT Future (2026-03-27)"
    );
}
