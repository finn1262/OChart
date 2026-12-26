//! App-level acceptance tests for the centred multi-source symbol search popup (issue #69):
//! open via the pane header symbol button, via typing on the focused chart and via the
//! palette command / shortcut; multi-source rows with descriptions, market badges and source
//! logos; live filtering; exact-first ranking; source and market filters; keyboard navigation;
//! mouse hover/click; virtualized scrolling over the complete cached catalogs; loading the
//! chosen venue + symbol in one edit; cache v2 / v1 compatibility and startup prewarm of every
//! live venue. All payloads are synthetic provider-shaped fixtures served by a local mock.

mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use common::mocks::{MockWsServer, WsStep, find_subslice};
use common::{START_TIME_MS, TestApp, TestRoot};
use ochart::app::App;
use ochart::commands::{CMD_LAYOUT_HORIZONTAL, CMD_SEARCH_SYMBOL};
use ochart::ids;
use ochart::live_feed::AdapterProvider;
use ochart::state::AppOptions;
use ochart::symbol_catalog::{CatalogSource, CatalogStatus, cache_file_path, parse_cache};
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, DeribitAdapter, HyperliquidAdapter,
    KrakenAdapter, MarketType, OkxAdapter, VenueAdapter,
};
use ochart_engine::DrawingTool;
use ochart_platform::{InputEvent, Key, Modifiers};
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
    ("BINANCE", 8),
    ("BYBIT", 8),
    ("OKX", 7),
    ("COINBASE", 7),
    ("KRAKEN", 8),
    ("HYPERLIQUID", 5),
    ("DERIBIT", 6),
];
const TOTAL_FIXTURE_SYMBOLS: usize = 49;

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

    fn with_binance(binance_body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind search mock");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(SearchState {
            requests: Vec::new(),
            binance_body: binance_body.to_owned(),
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
    t.wait_until(Duration::from_secs(12), move |t| {
        EXPECTED_COUNTS.iter().all(|(venue, count)| {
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
        })
    });
}

fn open_popup(t: &mut TestApp) {
    assert!(t.app.run_command(CMD_SEARCH_SYMBOL));
    t.frame();
    t.frame();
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
fn pane_symbol_click_opens_centred_popup_across_all_seven_sources_and_esc_restores_focus() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 8);
    t.frame();

    // The pane header symbol is a focusable button showing the active symbol.
    let button = t.ensure_node(ids::pane_symbol(0));
    assert_eq!(button.role, Role::Button);
    assert_eq!(button.name, "BTCUSD");

    t.click_id(ids::pane_symbol(0));
    t.frame();
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.symbol_search_query(), "");
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    assert_eq!(t.app.symbol_search_source(), None);
    assert_eq!(t.app.symbol_search_market(), None);

    // Centred, large overlay panel inside the window.
    let modal = t.ensure_node(ids::symbol_search_modal());
    let centre_x = modal.bounds.x + modal.bounds.w * 0.5;
    assert!(
        (centre_x - 720.0).abs() <= 1.0,
        "popup centre x: {centre_x}"
    );
    assert_eq!(modal.bounds.w, 720.0);
    assert!(modal.bounds.x >= 0.0 && modal.bounds.right() <= 1440.0);
    assert!(modal.bounds.y > 0.0 && modal.bounds.bottom() < 900.0);
    let centre_y = modal.bounds.y + modal.bounds.h * 0.5;
    assert!(
        (centre_y - 450.0).abs() < 120.0,
        "popup is roughly centred vertically: {centre_y}"
    );

    // Every one of the seven live sources contributes rows to the default list.
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), TOTAL_FIXTURE_SYMBOLS);
    let venues: BTreeSet<String> = rows.iter().map(|row| row.venue().to_owned()).collect();
    let expected_venues: BTreeSet<String> = EXPECTED_COUNTS
        .iter()
        .map(|(venue, _)| (*venue).to_owned())
        .collect();
    assert_eq!(venues, expected_venues);
    let binance_btc = rows
        .iter()
        .find(|row| row.venue() == "BINANCE" && row.ticker() == "BTCUSDT")
        .expect("binance BTCUSDT row");
    assert_eq!(binance_btc.description(), "BTC / USDT");
    assert_eq!(binance_btc.market_type(), MarketType::Spot);
    assert_eq!(binance_btc.symbol().base(), "BTC");
    let deribit_future = rows
        .iter()
        .find(|row| row.venue() == "DERIBIT" && row.ticker() == "BTC-27MAR26")
        .expect("deribit dated future row");
    assert_eq!(deribit_future.description(), "BTC 27MAR26 Future");
    assert_eq!(deribit_future.market_type(), MarketType::Future);
    let hyperliquid_btc = rows
        .iter()
        .find(|row| row.venue() == "HYPERLIQUID" && row.ticker() == "BTC")
        .expect("hyperliquid row");
    assert_eq!(hyperliquid_btc.description(), "BTC Perpetual");
    assert_eq!(hyperliquid_btc.market_type(), MarketType::Perpetual);

    // The list is virtualized: only the visible window (+ overscan) is realized.
    let list = t.ensure_node(ids::symbol_search_list());
    assert!(
        list.children.len() < rows.len(),
        "realized {} of {} rows",
        list.children.len(),
        rows.len()
    );
    assert!(
        list.children.len() >= 8,
        "visible rows: {}",
        list.children.len()
    );
    let viewport: Vec<String> = list
        .children
        .iter()
        .map(|child| child.name.clone())
        .collect();
    // Same ticker on two sources is two separate rows inside the visible window.
    let btcusdt_rows = viewport
        .iter()
        .filter(|name| name.starts_with("BTCUSDT "))
        .count();
    assert_eq!(
        btcusdt_rows, 2,
        "BTCUSDT from Binance and Bybit: {viewport:?}"
    );
    let text = t.semantics_text();
    for needle in [
        "Search symbols",
        "BTCUSDT",
        "BTC / USDT",
        "Spot",
        "Binance",
        "Bybit",
        "All sources",
        "All types",
        "49 symbols | 7 sources",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in: {text}");
    }
    assert!(t.app.symbol_search_summary().contains("49 symbols"));
    assert!(t.app.symbol_search_summary().contains("7 sources"));

    // Live filtering: a query reveals Deribit/Hyperliquid rows and their badges/descriptions.
    t.set_text_input(ids::symbol_search_input(), "xaaa");
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 7, "XAAA across seven sources: {rows:?}");
    let text = t.semantics_text();
    for needle in [
        "XAAA",
        "Deribit",
        "Hyperliquid",
        "Perp",
        "XAAA_USDC Perpetual",
        "XAAA Perpetual",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in: {text}");
    }

    // Escape closes on the first press even after typing (TextCancelled path) and restores
    // focus to the pane header symbol button that opened the popup.
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert!(t.node(ids::symbol_search_modal()).is_none());
    assert_eq!(t.app.focused_widget(), Some(ids::pane_symbol(0)));
}

#[test]
fn typing_on_focused_chart_opens_popup_seeded_and_results_update_live_exact_first() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 8);
    t.frame();

    // Click the chart body: keyboard focus is no longer on any field.
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    t.click_at(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    assert_eq!(t.app.focused_widget(), None);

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
    let rows = t.app.symbol_search_rows().to_vec();
    assert!(rows.iter().any(|row| row.ticker() == "BTCUSDT"));
    assert!(rows.iter().any(|row| row.ticker() == "BTC-USD"));
    assert!(
        rows.iter()
            .all(|row| row.ticker().to_ascii_lowercase().contains('b')
                || row.description().to_ascii_lowercase().contains('b')
                || row.symbol().base().to_ascii_lowercase().contains('b'))
    );
    assert!(
        rows.iter().any(|row| row.ticker() == "XBBBUSDT"),
        "base/description/symbol contains matches are included"
    );

    // Complete exact ticker: only exact matches remain and both sources rank first.
    t.type_text("tcusdt");
    assert_eq!(t.app.symbol_search_query(), "btcusdt");
    let rows: Vec<(String, String)> = t
        .app
        .symbol_search_rows()
        .iter()
        .map(|row| (row.venue().to_owned(), row.ticker().to_owned()))
        .collect();
    // Separators are ignored, so OKX's BTC-USDT is an exact match too; exact matches rank
    // together before any prefix/contains match.
    assert_eq!(
        rows,
        vec![
            (String::from("BINANCE"), String::from("BTCUSDT")),
            (String::from("BYBIT"), String::from("BTCUSDT")),
            (String::from("OKX"), String::from("BTC-USDT")),
        ]
    );

    // Exact matches rank before prefix and contains matches; separators are ignored.
    t.set_text_input(ids::symbol_search_input(), "btc");
    let rows = t.app.symbol_search_rows().to_vec();
    let position = |ticker: &str, venue: &str| {
        rows.iter()
            .position(|row| row.ticker() == ticker && row.venue() == venue)
            .unwrap_or_else(|| panic!("{venue}:{ticker} in rows"))
    };
    let binance_btc = position("BTCUSDT", "BINANCE");
    let contains_btc = position("XDDDBTC", "BINANCE");
    assert!(binance_btc < contains_btc, "exact ranks before contains");
    assert_eq!(
        rows[0].ticker(),
        "BTC",
        "shortest exact match is Hyperliquid BTC"
    );
    for query in ["btc/usdt", "btc-usdt"] {
        t.set_text_input(ids::symbol_search_input(), query);
        let top: Vec<(&str, &str)> = t
            .app
            .symbol_search_rows()
            .iter()
            .take(3)
            .map(|row| (row.venue(), row.ticker()))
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
    }

    // Descriptions are searchable: "future" finds only Deribit dated futures.
    t.set_text_input(ids::symbol_search_input(), "future");
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.venue() == "DERIBIT" && row.market_type() == MarketType::Future)
    );
    assert!(rows.iter().any(|row| row.ticker() == "BTC-27MAR26"));
    assert!(rows.iter().any(|row| row.ticker() == "XBBB-25DEC26"));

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
fn source_and_market_filters_combine_reset_and_clamp_selection() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 8);
    open_popup(&mut t);

    // Market types present across all sources: All, Spot, Perp, Future.
    t.choose_dropdown(ids::symbol_search_market(), 3);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Future));
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.venue() == "DERIBIT" && row.market_type() == MarketType::Future)
    );
    let text = t.semantics_text();
    assert!(text.contains("BTC-27MAR26") && text.contains("BTC 27MAR26 Future"));
    assert!(text.contains("Future"), "{text}");

    // Source filter (venue picker order: All, Binance, Bybit, OKX, Coinbase, Kraken,
    // Hyperliquid, Deribit).
    t.choose_dropdown(ids::symbol_search_source(), 7);
    assert_eq!(t.app.symbol_search_source(), Some("DERIBIT"));
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Future));
    assert_eq!(t.app.symbol_search_rows().len(), 2);

    // For Deribit the market filter now lists only All types, Perp, Future.
    t.choose_dropdown(ids::symbol_search_market(), 1);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Perpetual));
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .all(|row| row.market_type() == MarketType::Perpetual)
    );
    assert!(rows.iter().all(|row| row.venue() == "DERIBIT"));
    let tickers: Vec<&str> = rows.iter().map(|row| row.ticker()).collect();
    assert!(tickers.contains(&"BTC-PERPETUAL"));
    assert!(tickers.contains(&"SOL_USDC-PERPETUAL"));

    // Switching to Binance (spot only) clamps the market filter back to All types.
    t.choose_dropdown(ids::symbol_search_source(), 1);
    assert_eq!(t.app.symbol_search_source(), Some("BINANCE"));
    assert_eq!(
        t.app.symbol_search_market(),
        None,
        "Perp filter clamps on Binance"
    );
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 8);
    assert!(
        rows.iter()
            .all(|row| row.venue() == "BINANCE" && row.market_type() == MarketType::Spot)
    );
    let text = t.semantics_text();
    assert!(text.contains("8 symbols | 1 source"), "{text}");
    assert!(text.contains("XBBBUSDT"), "{text}");
    assert!(
        !text.contains("Deribit"),
        "Deribit rows filtered out: {text}"
    );

    // Back to all sources restores the complete combined list.
    t.choose_dropdown(ids::symbol_search_source(), 0);
    assert_eq!(t.app.symbol_search_source(), None);
    assert_eq!(t.app.symbol_search_rows().len(), TOTAL_FIXTURE_SYMBOLS);

    // Combining source + market + query: Hyperliquid perpetuals containing "perpetual".
    t.choose_dropdown(ids::symbol_search_source(), 6);
    assert_eq!(t.app.symbol_search_source(), Some("HYPERLIQUID"));
    t.choose_dropdown(ids::symbol_search_market(), 1);
    assert_eq!(t.app.symbol_search_market(), Some(MarketType::Perpetual));
    assert_eq!(t.app.symbol_search_rows().len(), 5);
    t.set_text_input(ids::symbol_search_input(), "btc");
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].ticker(), "BTC");
    assert_eq!(rows[0].description(), "BTC Perpetual");
    assert!(
        t.semantics_text()
            .contains("1 match | 1 of 5 symbols | 1 source")
    );

    // Query and filter changes reset the selection to the first row.
    t.choose_dropdown(ids::symbol_search_source(), 0);
    t.choose_dropdown(ids::symbol_search_market(), 0);
    assert_eq!(t.app.symbol_search_market(), None);
    t.set_text_input(ids::symbol_search_input(), "xaaa");
    assert_eq!(t.app.symbol_search_rows().len(), 7);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 2);
    t.set_text_input(ids::symbol_search_input(), "eth");
    assert_eq!(t.app.symbol_search_selected(), 0);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 1);
    t.choose_dropdown(ids::symbol_search_source(), 3);
    assert_eq!(t.app.symbol_search_selected(), 0);
    assert_eq!(t.app.symbol_search_source(), Some("OKX"));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
}

#[test]
fn keyboard_navigation_enter_loads_exact_row_undo_and_same_ticker_sources_stay_separate() {
    let root = TestRoot::new();
    let server = SearchServer::start();
    let ws = sleep_ws();
    let mut t = launch(&root, &server, &ws);
    wait_all_live(&mut t, 8);
    open_popup(&mut t);

    t.set_text_input(ids::symbol_search_input(), "xaaa");
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), 7);
    // Ranking: exact base/symbol matches by ticker length then source; prefix contains last.
    let order: Vec<(&str, &str)> = rows.iter().map(|row| (row.venue(), row.ticker())).collect();
    assert_eq!(
        order,
        vec![
            ("HYPERLIQUID", "XAAA"),
            ("KRAKEN", "XAAAUSD"),
            ("BINANCE", "XAAAUSDT"),
            ("BYBIT", "XAAAUSDT"),
            ("COINBASE", "XAAA-USDC"),
            ("OKX", "XAAA-USDT"),
            ("DERIBIT", "XAAA_USDC-PERPETUAL"),
        ]
    );
    assert_eq!(t.app.symbol_search_selected(), 0);

    // Up on the first row clamps; Down/Down/Up move the selection and the list semantics
    // mark the selected item.
    t.key(Key::Up);
    assert_eq!(t.app.symbol_search_selected(), 0);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 2);
    t.key(Key::Up);
    assert_eq!(t.app.symbol_search_selected(), 1);
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.app.symbol_search_selected(), 4);
    t.key(Key::PageUp);
    assert_eq!(
        t.app.symbol_search_selected(),
        0,
        "PageUp clamps to the first row"
    );
    t.key(Key::PageDown);
    assert_eq!(
        t.app.symbol_search_selected(),
        6,
        "a page (9 rows) clamps to the last of the 7 rows"
    );
    for _ in 0..4 {
        t.key(Key::Up);
    }
    assert_eq!(t.app.symbol_search_selected(), 2);
    t.frame();
    let selected_item = t.ensure_node(ids::symbol_search_list().child("item#2"));
    assert!(selected_item.state.contains(StateFlags::SELECTED));
    let expected = rows[2].clone();
    assert_eq!(expected.venue(), "BINANCE");
    assert_eq!(expected.ticker(), "XAAAUSDT");

    // Enter loads the selected row from its exact source, closing the popup and starting a
    // single Binance history request for the ticker.
    let undo_before = t.app.undo_depth();
    t.key(Key::Enter);
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    assert_eq!(t.app.undo_depth(), undo_before + 1);
    wait_request_count(&mut t, &server, "/api/v3/klines", 1);
    let klines = server.requests_matching("/api/v3/klines");
    assert_eq!(klines.len(), 1, "one history request: {klines:?}");
    assert!(klines[0].contains("symbol=XAAAUSDT"), "{}", klines[0]);

    // The switch was one undoable edit.
    t.key_mods(Key::Char('z'), ctrl());
    assert_eq!(t.app.pane_venue(0), Some("DEMO"));
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));

    // The same ticker on different venues is separate rows; clicking the Bybit row loads
    // Bybit, then clicking the Binance row loads Binance.
    open_popup(&mut t);
    t.set_text_input(ids::symbol_search_input(), "xaaausdt");
    let rows: Vec<(String, String)> = t
        .app
        .symbol_search_rows()
        .iter()
        .map(|row| (row.venue().to_owned(), row.ticker().to_owned()))
        .collect();
    // OKX's XAAA-USDT compact form is the same ticker with separators ignored, so it is a
    // third exact row; Binance and Bybit XAAAUSDT stay separate rows too.
    assert_eq!(
        rows,
        vec![
            (String::from("BINANCE"), String::from("XAAAUSDT")),
            (String::from("BYBIT"), String::from("XAAAUSDT")),
            (String::from("OKX"), String::from("XAAA-USDT")),
        ]
    );
    t.click_id(ids::symbol_search_list().child("item#1"));
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BYBIT"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    wait_request_count(&mut t, &server, "/v5/market/kline", 1);
    let bybit_klines = server.requests_matching("/v5/market/kline");
    assert!(
        bybit_klines
            .iter()
            .any(|target| target.contains("symbol=XAAAUSDT")),
        "Bybit history request: {bybit_klines:?}"
    );

    open_popup(&mut t);
    t.set_text_input(ids::symbol_search_input(), "xaaausdt");
    t.click_id(ids::symbol_search_list().child("item#0"));
    t.frame();
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("XAAAUSDT"));
    wait_request_count(&mut t, &server, "/api/v3/klines", 2);
    let klines = server.requests_matching("/api/v3/klines");
    assert_eq!(klines.len(), 2);
    assert!(
        klines
            .iter()
            .all(|target| target.contains("symbol=XAAAUSDT"))
    );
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
    open_popup(&mut t);

    // No 30-row cap: the popup exposes the whole catalog (120 Binance + 29 others... 49-8+120).
    let total = 120 + (TOTAL_FIXTURE_SYMBOLS - 8);
    let rows = t.app.symbol_search_rows().to_vec();
    assert_eq!(rows.len(), total, "full combined catalog without cap");
    assert_eq!(rows[0].ticker(), "BTCUSDT");
    assert_eq!(rows[1].ticker(), "SYM000USDT");

    let list = t.ensure_node(ids::symbol_search_list());
    let realized = list.children.len();
    assert!(
        (8..20).contains(&realized),
        "virtualized realized rows: {realized} of {total}"
    );
    assert!(t.node(ids::symbol_search_list().child("item#0")).is_some());
    assert!(t.node(ids::symbol_search_list().child("item#40")).is_none());

    // Mouse wheel over the list scrolls the virtual list inside the modal (not the page).
    // The row height is 40 DIP: -320 DIP scrolls down exactly 8 rows.
    let row_h = ochart::state::SYMBOL_SEARCH_ROW_HEIGHT;
    assert_eq!(row_h, 40.0);
    let cx = list.bounds.x + list.bounds.w * 0.5;
    let cy = list.bounds.y + 60.0;
    t.wheel_event(cx, cy, -320.0);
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

    // Hover moves the selection to the row under the pointer: two rows below the top of
    // the viewport after 8 scrolled rows is absolute row 10.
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
    let expected = rows[10].clone();
    assert_eq!(expected.venue(), "BINANCE");
    assert_eq!(expected.ticker(), "SYM009USDT");

    // Clicking the hovered row loads that ticker from Binance and closes the popup.
    t.click_at(cx, hover_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_eq!(t.app.pane_venue(0), Some("BINANCE"));
    assert_eq!(t.app.pane_symbol(0), Some("SYM009USDT"));
    wait_request_count(&mut t, &server, "/api/v3/klines", 1);
    let klines = server.requests_matching("/api/v3/klines");
    assert!(
        klines
            .iter()
            .any(|target| target.contains("symbol=SYM009USDT")),
        "clicked row history request: {klines:?}"
    );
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

    // Ctrl+Shift+S opens the same popup directly; Shift+Esc... Escape closes it.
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
fn startup_prewarms_every_venue_writes_v2_caches_reloads_without_fetch_and_reads_v1() {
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
        wait_all_live(&mut t, 8);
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
        // Hyperliquid meta discovery is POST /info; the write cache also contains v2 files.
        let workspace = root.workspace_dir();
        for (venue, count) in EXPECTED_COUNTS {
            let path = cache_file_path(&workspace, venue);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{venue} cache: {error}"));
            assert!(
                text.starts_with(&format!("ochart-symbol-cache\tv2\t{venue}\t")),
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
            .find(|symbol| symbol.symbol() == "BTC-27MAR26")
            .expect("BTC-27MAR26 cached");
        assert_eq!(future.market_type(), MarketType::Future);
        assert_eq!(future.description(), "BTC 27MAR26 Future");
        deribit_symbols = deribit_symbols_from(t.app.symbol_catalog("DERIBIT").expect("catalog"));
        hyperliquid_cache = std::fs::read_to_string(cache_file_path(&workspace, "HYPERLIQUID"))
            .expect("hyperliquid cache");
    }

    // Second run with fresh v2 caches: all venues load from cache; no discovery request.
    {
        let server = SearchServer::start();
        let mut t = launch(&root, &server, &ws);
        t.frame_n(6);
        assert!(
            server.requests().is_empty(),
            "fresh v2 caches must not fetch: {:?}",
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

    // Third run: a legacy v1 cache still loads (metadata upgraded from the adapter) and a v2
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
        assert_ne!(corrupt, hyperliquid_cache, "v2 cache carries perp fields");
        std::fs::write(cache_file_path(&workspace, "HYPERLIQUID"), corrupt)
            .expect("write corrupt v2 cache");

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
            .find(|symbol| symbol.symbol() == "BTC-27MAR26")
            .expect("future");
        assert_eq!(future.market_type(), MarketType::Future);
        assert_eq!(future.description(), "BTC 27MAR26 Future");

        let warnings = t.app.load_warnings().join("\n");
        assert!(
            warnings.contains("Symbol catalog cache for HYPERLIQUID was corrupt"),
            "corrupt v2 cache warning: {warnings}"
        );
        assert!(
            workspace.join("symbols-hyperliquid.cache.corrupt").exists(),
            "corrupt v2 cache quarantined"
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
    wait_all_live(&mut t, 8);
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
    open_popup(&mut t);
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
    open_popup(&mut t);
    let modal = t.ensure_node(ids::symbol_search_modal());
    let close_x = modal.bounds.x + modal.bounds.w - 26.0;
    let close_y = modal.bounds.y + 26.0;
    t.click_at(close_x, close_y);
    t.frame();
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (c) Escape with keyboard focus on the Source dropdown.
    open_popup(&mut t);
    t.key(Key::Tab);
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_source()));
    t.key(Key::Escape);
    assert!(!t.app.symbol_search_open());
    assert_chart_untouched(&t);

    // (d) Escape with keyboard focus on the results list
    // (initial input -> Source dropdown -> Market type dropdown -> list).
    open_popup(&mut t);
    t.key(Key::Tab);
    t.key(Key::Tab);
    t.key(Key::Tab);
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
    open_popup(&mut t);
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
