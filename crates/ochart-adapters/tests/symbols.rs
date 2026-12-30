//! Deterministic mock-server tests for instrument-list discovery and the server-clock API.
//!
//! Every test binds an ephemeral loopback port and drives real ochart-net HTTP requests
//! against synthetic provider-shaped fixtures under fixtures/providers. No real venue data or
//! internet access is used.

mod common;

use std::sync::{Arc, Mutex};

use common::{TestRequest, TestServer, read_http_request, respond, start_http_server};
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, ContractStyle, DeribitAdapter, Expiry,
    HyperliquidAdapter, KrakenAdapter, MAX_SYMBOLS_BODY_BYTES, MarketType, OkxAdapter,
    VenueAdapter,
};
use ochart_core::Timeframe;
use ochart_net::{CancelToken, HttpClient, HttpMethod, HttpRequest, HttpResponse};

const BINANCE_FIXTURE: &str = include_str!("../../../fixtures/providers/binance/symbols.json");
const BYBIT_PAGE1: &str = include_str!("../../../fixtures/providers/bybit/symbols.json");
const BYBIT_PAGE2: &str = include_str!("../../../fixtures/providers/bybit/symbols_page2.json");
const OKX_FIXTURE: &str = include_str!("../../../fixtures/providers/okx/symbols.json");
const COINBASE_PAGE1: &str = include_str!("../../../fixtures/providers/coinbase/symbols.json");
const COINBASE_PAGE2: &str =
    include_str!("../../../fixtures/providers/coinbase/symbols_page2.json");
const KRAKEN_FIXTURE: &str = include_str!("../../../fixtures/providers/kraken/symbols.json");
const HYPERLIQUID_FIXTURE: &str =
    include_str!("../../../fixtures/providers/hyperliquid/symbols.json");
const DERIBIT_FIXTURE: &str = include_str!("../../../fixtures/providers/deribit/symbols.json");

fn adapter_with_endpoints(id: &str, rest: &str) -> Arc<dyn VenueAdapter> {
    let ws = "ws://127.0.0.1:1";
    match id {
        "binance" => Arc::new(BinanceAdapter::with_endpoints(rest, ws).expect("binance")),
        "bybit" => Arc::new(BybitAdapter::with_endpoints(rest, ws).expect("bybit")),
        "okx" => Arc::new(OkxAdapter::with_endpoints(rest, ws).expect("okx")),
        "coinbase" => Arc::new(CoinbaseAdapter::with_endpoints(rest, ws).expect("coinbase")),
        "kraken" => Arc::new(KrakenAdapter::with_endpoints(rest, ws).expect("kraken")),
        "hyperliquid" => {
            Arc::new(HyperliquidAdapter::with_endpoints(rest, ws).expect("hyperliquid"))
        }
        "deribit" => Arc::new(DeribitAdapter::with_endpoints(rest, ws).expect("deribit")),
        other => panic!("unknown venue id {other}"),
    }
}

fn fixture_http_server(pages: &[&str]) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    start_http_server(
        pages
            .iter()
            .map(|body| ("200 OK".to_owned(), body.as_bytes().to_vec()))
            .collect(),
    )
}

struct RawResponse {
    status: &'static str,
    headers: Vec<(&'static str, &'static str)>,
    body: Vec<u8>,
}

fn start_raw_server(responses: Vec<RawResponse>) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let responses = Arc::new(responses);
    let server = TestServer::start(move |mut stream, handle| {
        if let Some(request) = read_http_request(&mut stream) {
            if let Ok(mut guard) = recorded.lock() {
                guard.push(request);
            }
            let response = &responses[handle.index.min(responses.len() - 1)];
            let headers = response
                .headers
                .iter()
                .map(|(name, value)| (*name, *value))
                .collect::<Vec<_>>();
            respond(&mut stream, response.status, &headers, &response.body);
        }
    });
    (server, requests)
}

fn symbols_of(adapter: &dyn VenueAdapter) -> Vec<String> {
    adapter
        .default_symbols()
        .into_iter()
        .map(|symbol| symbol.symbol().to_owned())
        .collect()
}

/// Asserts the discovery contract for every listed symbol: round-trip through the adapter's
/// canonical mapping, validate every mapped timeframe, build a history request and build a
/// live subscription.
fn assert_discovery_contract(
    id: &str,
    adapter: &dyn VenueAdapter,
    symbols: &[ochart_adapters::CanonicalSymbol],
) {
    assert!(!symbols.is_empty(), "{id}: no symbols listed");
    let mut previous: Option<&str> = None;
    for symbol in symbols {
        assert_eq!(symbol.venue(), adapter.descriptor().venue_code(), "{id}");
        if let Some(previous) = previous {
            assert!(
                previous < symbol.symbol(),
                "{id}: not strictly sorted/deduped ({previous} then {})",
                symbol.symbol()
            );
        }
        previous = Some(symbol.symbol());
        assert!(!symbol.symbol().is_empty());
        assert!(!symbol.venue_symbol().is_empty());
        assert!(!symbol.display_name().is_empty());
        let mapped = adapter
            .canonical_symbol(symbol.symbol())
            .unwrap_or_else(|| panic!("{id}: {} does not canonicalize", symbol.symbol()));
        assert!(
            symbol.matches_canonical_identity(&mapped),
            "{id}: {} does not round-trip: expected {:?}, mapped {:?}",
            symbol.symbol(),
            symbol,
            mapped
        );
        for timeframe in Timeframe::ALL {
            let series = symbol
                .series_key(timeframe)
                .unwrap_or_else(|error| panic!("{id}: {} {error}", symbol.symbol()));
            adapter.validate_series(&series).unwrap_or_else(|error| {
                panic!("{id}: {} {} {error}", symbol.symbol(), timeframe.code())
            });
            if adapter.descriptor().interval(timeframe).is_some() {
                let request = adapter
                    .history_request(&series, 1, None)
                    .unwrap_or_else(|error| {
                        panic!(
                            "{id}: {} {} history request: {error}",
                            symbol.symbol(),
                            timeframe.code()
                        )
                    });
                assert!(matches!(
                    request.method(),
                    HttpMethod::Get | HttpMethod::Post
                ));
            }
        }
        let m1 = symbol.series_key(Timeframe::M1).expect("m1 series");
        if adapter.descriptor().supports_live() {
            let subscription = adapter
                .live_subscription(&m1)
                .unwrap_or_else(|error| panic!("{id}: {} subscription: {error}", symbol.symbol()));
            assert!(subscription.ws_url.to_string().starts_with("ws"));
        }
    }
}

struct Expected {
    id: &'static str,
    venue: &'static str,
    pages: &'static [&'static str],
    listed: &'static [&'static str],
    path: &'static str,
    post: bool,
}

const EXPECTED: &[Expected] = &[
    Expected {
        id: "binance",
        venue: "BINANCE",
        pages: &[BINANCE_FIXTURE],
        listed: &[
            "BTCUSDT", "ETHUSDT", "XAAAUSDT", "XBBBUSDT", "XCCCUSDC", "XDDDBTC", "XEEEETH",
            "XFFFTRY", "XGGGJPY",
        ],
        path: "/api/v3/exchangeInfo",
        post: false,
    },
    Expected {
        id: "bybit",
        venue: "BYBIT",
        pages: &[BYBIT_PAGE1, BYBIT_PAGE2],
        listed: &[
            "BTCUSDT", "ETHUSDT", "XAAAUSDT", "XBBBUSDT", "XCCCEUR", "XDDDUSDC", "XHHHUSDT",
            "XIIIBTC",
        ],
        path: "/v5/market/instruments-info",
        post: false,
    },
    Expected {
        id: "okx",
        venue: "OKX",
        pages: &[OKX_FIXTURE],
        listed: &[
            "BTC-USDT",
            "ETH-USDT",
            "XAAA-USDT",
            "XBBB-USDC",
            "XCCC-EUR",
            "XDDD-BTC",
            "XEEE-TRY",
        ],
        path: "/api/v5/public/instruments",
        post: false,
    },
    Expected {
        id: "coinbase",
        venue: "COINBASE",
        pages: &[COINBASE_PAGE1, COINBASE_PAGE2],
        listed: &[
            "BTC-USD",
            "ETH-USD",
            "XAAA-USDC",
            "XDDD-EUR",
            "XEEE-GBP",
            "XFFF-BTC",
            "XGGG-INR",
        ],
        path: "/api/v3/brokerage/market/products",
        post: false,
    },
    Expected {
        id: "kraken",
        venue: "KRAKEN",
        pages: &[KRAKEN_FIXTURE],
        listed: &[
            "ETHUSD",
            "XAAAUSD",
            "XBBBUSD",
            "XBTUSD",
            "XCCCEUR",
            "XDDDUSDT",
            "XEEEETH",
            "XHHHGBP",
            "XJJJCHF",
            "XKKKPYUSD",
            "XLLLXBT",
        ],
        path: "/0/public/AssetPairs",
        post: false,
    },
    Expected {
        id: "hyperliquid",
        venue: "HYPERLIQUID",
        pages: &[HYPERLIQUID_FIXTURE],
        listed: &["BTC", "ETH", "XAAA", "XBBB", "kPEPE"],
        path: "/info",
        post: true,
    },
    Expected {
        id: "deribit",
        venue: "DERIBIT",
        pages: &[DERIBIT_FIXTURE],
        listed: &[
            "BTC-27MAR28",
            "BTC-PERPETUAL",
            "ETH-PERPETUAL",
            "SOL_USDC-PERPETUAL",
            "XAAA_USDC-PERPETUAL",
            "XBBB_USDC-25DEC28",
        ],
        path: "/api/v2/public/get_instruments",
        post: false,
    },
];

#[test]
fn symbol_discovery_lists_expected_symbols_and_contract_holds_for_all_venues() {
    let client = HttpClient::new();
    for case in EXPECTED {
        let (server, requests) = fixture_http_server(case.pages);
        let rest = server.url("http", "");
        let adapter = adapter_with_endpoints(case.id, &rest);
        assert_eq!(adapter.descriptor().venue_code(), case.venue, "{}", case.id);
        let cancel = CancelToken::new();
        let symbols = adapter
            .fetch_symbols(&client, &cancel)
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        let listed: Vec<&str> = symbols.iter().map(|symbol| symbol.symbol()).collect();
        assert_eq!(listed, case.listed, "{}", case.id);
        assert_discovery_contract(case.id, adapter.as_ref(), &symbols);
        // Every listed symbol carries a non-empty description and an honest market type.
        for symbol in &symbols {
            assert!(
                !symbol.description().trim().is_empty(),
                "{}: {} has no description",
                case.id,
                symbol.symbol()
            );
            let expected_type = match case.id {
                "hyperliquid" => MarketType::Perpetual,
                "deribit" if symbol.symbol().ends_with("-PERPETUAL") => MarketType::Perpetual,
                "deribit" => MarketType::Future,
                _ => MarketType::Spot,
            };
            assert_eq!(
                symbol.market_type(),
                expected_type,
                "{}: {} market type",
                case.id,
                symbol.symbol()
            );
        }
        let symbol_named = |name: &str| {
            symbols
                .iter()
                .find(|symbol| symbol.symbol() == name)
                .unwrap_or_else(|| panic!("{}: missing {name}", case.id))
        };
        let (sample, description) = match case.id {
            "binance" => ("BTCUSDT", "BTC / USDT"),
            "bybit" => ("BTCUSDT", "BTC / USDT"),
            "okx" => ("BTC-USDT", "BTC / USDT"),
            "coinbase" => ("BTC-USD", "BTC / USD"),
            "kraken" => ("XBTUSD", "BTC / USD"),
            "hyperliquid" => ("BTC", "BTC Perpetual"),
            "deribit" => ("BTC-PERPETUAL", "BTC Perpetual"),
            other => panic!("unexpected venue {other}"),
        };
        assert_eq!(
            symbol_named(sample).description(),
            description,
            "{}: {sample} description",
            case.id
        );
        if case.id == "deribit" {
            let dated = symbol_named("BTC-27MAR28");
            assert_eq!(dated.description(), "BTC 27MAR28 Future");
            assert_eq!(dated.market_type(), MarketType::Future);
            let second = symbol_named("XBBB_USDC-25DEC28");
            assert_eq!(second.description(), "XBBB 25DEC28 Future");
            assert_eq!(second.market_type(), MarketType::Future);
        }
        // Offline defaults carry the same metadata convention as discovery.
        for default in adapter.default_symbols() {
            if matches!(case.id, "hyperliquid" | "deribit") {
                assert_eq!(
                    default.market_type(),
                    MarketType::Perpetual,
                    "{}: default {} must be a perpetual",
                    case.id,
                    default.symbol()
                );
                assert!(
                    default.description().ends_with(" Perpetual"),
                    "{}: default {} description {:?}",
                    case.id,
                    default.symbol(),
                    default.description()
                );
            } else {
                assert_eq!(default.market_type(), MarketType::Spot, "{}", case.id);
            }
        }
        let recorded = requests.lock().expect("requests").clone();
        assert_eq!(recorded.len(), case.pages.len(), "{}: page count", case.id);
        for request in &recorded {
            assert_eq!(request.path(), case.path, "{}", case.id);
            if case.post {
                assert_eq!(request.method, "POST", "{}", case.id);
            } else {
                assert_eq!(request.method, "GET", "{}", case.id);
            }
        }
        if case.id == "binance" {
            let request = adapter.symbols_request().expect("binance request");
            assert_eq!(request.max_response_bytes(), MAX_SYMBOLS_BODY_BYTES);
            assert!(request.max_response_bytes() > 16 * 1024 * 1024);
        }
        if case.id == "hyperliquid" {
            let body: serde_json::Value =
                serde_json::from_slice(&recorded[0].body).expect("hyperliquid body");
            assert_eq!(body["type"], "meta");
        }
        // Every fixture-listed non-default symbol must differ from the offline defaults.
        if case.id != "binance" {
            let defaults = symbols_of(adapter.as_ref());
            assert!(
                listed
                    .iter()
                    .any(|symbol| !defaults.iter().any(|default| default == symbol)),
                "{}: expected at least one discovered non-default symbol",
                case.id
            );
        }
    }
}

#[test]
fn bybit_and_coinbase_follow_cursors_and_encode_them() {
    let client = HttpClient::new();

    let (server, requests) = fixture_http_server(&[BYBIT_PAGE1, BYBIT_PAGE2]);
    let adapter =
        BybitAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1").expect("bybit");
    let cancel = CancelToken::new();
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("bybit symbols");
    assert_eq!(symbols.len(), 8);
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 2);
    assert!(
        recorded[0].target.contains("category=spot&limit=1000"),
        "{}",
        recorded[0].target
    );
    assert!(!recorded[0].target.contains("nextPageCursor="));
    assert!(
        recorded[1]
            .target
            .contains("nextPageCursor=c3ludGhldGljLXBhZ2UtMg%3D%3D"),
        "cursor must be percent-encoded: {}",
        recorded[1].target
    );
    // parse_symbols on a single page returns that page's symbols sorted.
    let page_one = adapter
        .parse_symbols(BYBIT_PAGE1.as_bytes())
        .expect("page one");
    assert_eq!(page_one.len(), 6);

    let (server, requests) = fixture_http_server(&[COINBASE_PAGE1, COINBASE_PAGE2]);
    let adapter = CoinbaseAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("coinbase");
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("coinbase symbols");
    assert_eq!(symbols.len(), 7);
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 2);
    assert!(
        recorded[0].target.contains("limit=250"),
        "{}",
        recorded[0].target
    );
    assert!(
        recorded[1]
            .target
            .contains("cursor=cHJvZHVjdHNfY3Vyc29yOlBBR0Uy"),
        "{}",
        recorded[1].target
    );
}

#[test]
fn pagination_failures_loop_and_malformed_pages_are_rejected() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    // Repeating the same cursor is rejected instead of looping forever.
    let looping_page = BYBIT_PAGE1.replace("c3ludGhldGljLXBhZ2UtMg==", "same-cursor");
    let (server, _requests) = fixture_http_server(&[&looping_page, &looping_page]);
    let adapter =
        BybitAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1").expect("bybit");
    let error = adapter
        .fetch_symbols(&client, &cancel)
        .expect_err("cursor loop");
    assert!(
        error.message().contains("cursor repeated"),
        "{}",
        error.message()
    );

    // A malformed second page fails the whole fetch.
    let (server, _requests) = fixture_http_server(&[BYBIT_PAGE1, "{not json"]);
    let adapter =
        BybitAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1").expect("bybit");
    assert!(adapter.fetch_symbols(&client, &cancel).is_err());

    // A non-2xx page fails with the HTTP status in the message.
    let (server, _requests) = start_http_server(vec![
        ("200 OK".to_owned(), COINBASE_PAGE1.as_bytes().to_vec()),
        ("503 Service Unavailable".to_owned(), b"busy".to_vec()),
    ]);
    let adapter = CoinbaseAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("coinbase");
    let error = adapter.fetch_symbols(&client, &cancel).expect_err("status");
    assert!(
        error.message().contains("HTTP status 503"),
        "{}",
        error.message()
    );

    // A pre-cancelled token makes no request at all.
    let (server, requests) = fixture_http_server(&[OKX_FIXTURE]);
    let adapter =
        OkxAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1").expect("okx");
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let error = adapter
        .fetch_symbols(&client, &cancelled)
        .expect_err("cancelled");
    assert!(error.message().contains("cancelled"), "{}", error.message());
    assert!(requests.lock().expect("requests").is_empty());
}

#[test]
fn malformed_symbol_payloads_are_rejected_for_all_venues() {
    let bad_payloads: &[(&str, &[u8])] = &[
        ("binance", b""),
        ("binance", b"not json"),
        ("binance", b"{}"),
        ("binance", br#"{"symbols":{}}"#),
        ("binance", br#"{"symbols":[{"symbol":"XAAAUSDT"}]}"#),
        (
            "bybit",
            br#"{"retCode":10001,"retMsg":"bad request","result":{}}"#,
        ),
        (
            "bybit",
            br#"{"retCode":0,"retMsg":"OK","result":{"list":{}}}"#,
        ),
        ("okx", br#"{"code":"50011","msg":"rate limit","data":[]}"#),
        ("okx", br#"{"code":"0","data":{}}"#),
        ("coinbase", br#"{"error":"not found"}"#),
        ("coinbase", br#"{"products":{}}"#),
        (
            "kraken",
            br#"{"error":["EQuery:Unknown asset pair"],"result":{}}"#,
        ),
        ("kraken", br#"{"error":[],"result":[]}"#),
        ("hyperliquid", br#"{"universe":{}}"#),
        ("deribit", br#"{"error":{"code":10001,"message":"bad"}}"#),
        ("deribit", br#"{"result":{}}"#),
    ];
    for (id, body) in bad_payloads {
        let adapter = adapter_with_endpoints(id, "http://127.0.0.1:1");
        let error = adapter.parse_symbols(body).err();
        assert!(
            error.is_some(),
            "{id}: malformed payload accepted: {body:?}"
        );
    }
    // Oversized instrument-list pages are rejected by the explicit size bound.
    let mut oversized = OKX_FIXTURE.as_bytes().to_vec();
    oversized.resize(ochart_adapters::MAX_SYMBOLS_PAGE_BYTES + 1, b' ');
    let okx = adapter_with_endpoints("okx", "http://127.0.0.1:1");
    let error = okx.parse_symbols(&oversized).expect_err("oversize");
    assert!(
        error.message().contains("byte limit"),
        "{}",
        error.message()
    );
    // A symbol payload larger than the 24 MiB Binance cap is rejected as well.
    let mut binance_oversized = vec![b' '; MAX_SYMBOLS_BODY_BYTES + 1];
    binance_oversized[0] = b'{';
    let binance = adapter_with_endpoints("binance", "http://127.0.0.1:1");
    let error = binance
        .parse_symbols(&binance_oversized)
        .expect_err("oversize");
    assert!(
        error.message().contains("byte limit"),
        "{}",
        error.message()
    );
}

#[test]
fn placeholders_without_discovery_report_unsupported() {
    struct NoDiscovery(BinanceAdapter);
    // The default trait methods are exercised through a tiny adapter delegating to Binance
    // metadata with the default (unsupported) symbols_request/server_time_request.
    impl VenueAdapter for NoDiscovery {
        fn descriptor(&self) -> &ochart_adapters::VenueDescriptor {
            self.0.descriptor()
        }
        fn default_symbols(&self) -> Vec<ochart_adapters::CanonicalSymbol> {
            self.0.default_symbols()
        }
        fn canonical_symbol(&self, input: &str) -> Option<ochart_adapters::CanonicalSymbol> {
            self.0.canonical_symbol(input)
        }
        fn max_history_bars(&self, timeframe: Timeframe) -> usize {
            self.0.max_history_bars(timeframe)
        }
        fn history_request(
            &self,
            series: &ochart_core::SeriesKey,
            limit: usize,
            end_time: Option<ochart_core::Time>,
        ) -> Result<HttpRequest, ochart_sdk::AdapterError> {
            self.0.history_request(series, limit, end_time)
        }
        fn parse_history(
            &self,
            series: &ochart_core::SeriesKey,
            body: &[u8],
        ) -> Result<Vec<ochart_core::BarUpdate>, ochart_sdk::AdapterError> {
            self.0.parse_history(series, body)
        }
        fn live_subscription(
            &self,
            series: &ochart_core::SeriesKey,
        ) -> Result<ochart_adapters::LiveSubscription, ochart_sdk::AdapterError> {
            self.0.live_subscription(series)
        }
        fn handle_ws_message(
            &self,
            series: &ochart_core::SeriesKey,
            message: &str,
        ) -> Result<Vec<ochart_core::BarUpdate>, ochart_sdk::AdapterError> {
            self.0.handle_ws_message(series, message)
        }
        fn throttle_history_request(
            &self,
            cancel: &CancelToken,
        ) -> Result<(), ochart_sdk::AdapterError> {
            self.0.throttle_history_request(cancel)
        }
        fn fetch_history(
            &self,
            client: &HttpClient,
            series: &ochart_core::SeriesKey,
            limit: usize,
            end_time: Option<ochart_core::Time>,
            cancel: &CancelToken,
        ) -> Result<Vec<ochart_core::BarUpdate>, ochart_sdk::AdapterError> {
            self.0
                .fetch_history(client, series, limit, end_time, cancel)
        }
    }
    let adapter = NoDiscovery(BinanceAdapter::new().expect("binance"));
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    assert!(adapter.symbols_request().is_none());
    assert!(adapter.parse_symbols(b"{}").is_err());
    let error = adapter
        .fetch_symbols(&client, &cancel)
        .expect_err("unsupported");
    assert!(
        error.message().contains("not supported"),
        "{}",
        error.message()
    );
    assert!(adapter.server_time_request().is_none());
    let error = adapter
        .fetch_server_time(&client, &cancel)
        .expect_err("unsupported");
    assert!(
        error.message().contains("not supported"),
        "{}",
        error.message()
    );
    let response = HttpResponse {
        status: 200,
        headers: Vec::new(),
        body: b"{}".to_vec(),
    };
    assert!(adapter.parse_server_time_response(&response).is_err());
}

fn assert_server_time(
    id: &str,
    responses: Vec<RawResponse>,
    expected_ms: i64,
    path: &str,
    method: &str,
) {
    let (server, requests) = start_raw_server(responses);
    let rest = server.url("http", "");
    let adapter = adapter_with_endpoints(id, &rest);
    let request = adapter
        .server_time_request()
        .unwrap_or_else(|| panic!("{id}: no server time request"));
    assert_eq!(
        request.max_response_bytes(),
        ochart_adapters::MAX_SERVER_TIME_BODY_BYTES
    );
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let server_time = adapter
        .fetch_server_time(&client, &cancel)
        .unwrap_or_else(|error| panic!("{id}: {error}"));
    assert_eq!(server_time, expected_ms, "{id}");
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 1, "{id}");
    assert_eq!(recorded[0].path(), path, "{id}");
    assert_eq!(recorded[0].method, method, "{id}");
}

#[test]
fn server_time_is_parsed_for_all_seven_venues() {
    assert_server_time(
        "binance",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"serverTime":1798272642896}"#.to_vec(),
        }],
        1_798_272_642_896,
        "/api/v3/time",
        "GET",
    );
    assert_server_time(
        "bybit",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"retCode":0,"retMsg":"OK","result":{"timeSecond":"1798272642","timeNano":"1798272642536223044","timeMicro":"1798272642536223"},"retExtInfo":{},"time":1798272642536}"#.to_vec(),
        }],
        1_798_272_642_536,
        "/v5/market/time",
        "GET",
    );
    assert_server_time(
        "okx",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"code":"0","data":[{"ts":"1798272644095"}],"msg":""}"#.to_vec(),
        }],
        1_798_272_644_095,
        "/api/v5/public/time",
        "GET",
    );
    assert_server_time(
        "coinbase",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"iso":"2026-12-26T08:10:43Z","epochSeconds":"1798272643","epochMillis":"1798272643597"}"#.to_vec(),
        }],
        1_798_272_643_597,
        "/api/v3/brokerage/time",
        "GET",
    );
    assert_server_time(
        "kraken",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"error":[],"result":{"unixtime":1798272643,"rfc1123":"Sat, 26 Dec 26 08:10:43 +0000"}}"#.to_vec(),
        }],
        1_798_272_643_000,
        "/0/public/Time",
        "GET",
    );
    // Hyperliquid: the live endpoint answers HTTP 422 to {"type":"time"}; the Date header is
    // the documented whole-second fallback.
    assert_server_time(
        "hyperliquid",
        vec![RawResponse {
            status: "422 Unprocessable Entity",
            headers: vec![("Date", "Sat, 26 Dec 2026 08:06:55 GMT")],
            body: b"Failed to deserialize the JSON body into the target type".to_vec(),
        }],
        1_798_272_415_000,
        "/info",
        "POST",
    );
    // Hyperliquid also accepts a JSON millisecond body when a 2xx response carries one.
    assert_server_time(
        "hyperliquid",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Date", "Sat, 26 Dec 2026 08:06:55 GMT")],
            body: br#"{"time":1798272642896}"#.to_vec(),
        }],
        1_798_272_642_896,
        "/info",
        "POST",
    );
    assert_server_time(
        "deribit",
        vec![RawResponse {
            status: "200 OK",
            headers: vec![("Content-Type", "application/json")],
            body: br#"{"jsonrpc":"2.0","result":1798272643066,"usIn":1798272643066120,"usOut":1798272643066162,"usDiff":42,"testnet":false}"#.to_vec(),
        }],
        1_798_272_643_066,
        "/api/v2/public/get_time",
        "GET",
    );
}

#[test]
fn server_time_errors_are_reported() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    // Non-2xx status for a venue without a Date-header fallback.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "503 Service Unavailable",
        headers: vec![("Date", "Sat, 26 Dec 2026 08:06:55 GMT")],
        body: Vec::new(),
    }]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""));
    let error = adapter
        .fetch_server_time(&client, &cancel)
        .expect_err("status");
    assert!(
        error.message().contains("HTTP status 503"),
        "{}",
        error.message()
    );

    // Malformed JSON body.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: b"{not json".to_vec(),
    }]);
    let adapter = adapter_with_endpoints("okx", &server.url("http", ""));
    assert!(adapter.fetch_server_time(&client, &cancel).is_err());

    // Missing timestamp field.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: br#"{"code":"0","data":[]}"#.to_vec(),
    }]);
    let adapter = adapter_with_endpoints("okx", &server.url("http", ""));
    assert!(adapter.fetch_server_time(&client, &cancel).is_err());

    // Non-positive timestamp.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: br#"{"serverTime":0}"#.to_vec(),
    }]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""));
    assert!(adapter.fetch_server_time(&client, &cancel).is_err());

    // Venue-level error payloads.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: br#"{"retCode":10001,"retMsg":"bad"}"#.to_vec(),
    }]);
    let adapter = adapter_with_endpoints("bybit", &server.url("http", ""));
    assert!(adapter.fetch_server_time(&client, &cancel).is_err());
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: br#"{"jsonrpc":"2.0","error":{"code":10001,"message":"bad"}}"#.to_vec(),
    }]);
    let adapter = adapter_with_endpoints("deribit", &server.url("http", ""));
    assert!(adapter.fetch_server_time(&client, &cancel).is_err());

    // Hyperliquid without a Date header or JSON time fails explicitly.
    let (server, _requests) = start_raw_server(vec![RawResponse {
        status: "422 Unprocessable Entity",
        headers: Vec::new(),
        body: b"nope".to_vec(),
    }]);
    let adapter = adapter_with_endpoints("hyperliquid", &server.url("http", ""));
    let error = adapter
        .fetch_server_time(&client, &cancel)
        .expect_err("no date");
    assert!(
        error.message().contains("Date header"),
        "{}",
        error.message()
    );

    // Cancelled before sending.
    let (server, requests) = start_raw_server(vec![RawResponse {
        status: "200 OK",
        headers: Vec::new(),
        body: br#"{"serverTime":1798272642896}"#.to_vec(),
    }]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""));
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let error = adapter
        .fetch_server_time(&client, &cancelled)
        .expect_err("cancelled");
    assert!(error.message().contains("cancelled"), "{}", error.message());
    assert!(requests.lock().expect("requests").is_empty());
}

#[test]
fn hyperliquid_date_header_fallback_is_limited_to_http_422() {
    let adapter = adapter_with_endpoints("hyperliquid", "http://127.0.0.1:1");
    let date = "Sat, 26 Dec 2026 08:06:55 GMT";
    let response = |status: u16, body: &[u8]| HttpResponse {
        status,
        headers: vec![(String::from("Date"), String::from(date))],
        body: body.to_vec(),
    };
    // The expected live HTTP 422 response uses the whole-second Date header fallback.
    let fallback = adapter
        .parse_server_time_response(&response(
            422,
            b"Failed to deserialize the JSON body into the target type",
        ))
        .expect("422 date fallback");
    assert_eq!(fallback, 1_798_272_415_000);
    // Other non-2xx statuses are errors even when a Date header is present.
    for status in [400u16, 429, 500, 503] {
        let error = adapter
            .parse_server_time_response(&response(status, b"busy"))
            .expect_err("non-422 status with Date must fail");
        assert!(
            error.message().contains(&format!("HTTP status {status}")),
            "{status}: {}",
            error.message()
        );
    }
    // A 2xx response with a malformed or unusable body fails even with a Date header.
    for body in [
        &b"not json"[..],
        b"{}",
        br#"{"time":0}"#,
        br#"{"error":"bad"}"#,
    ] {
        let error = adapter
            .parse_server_time_response(&response(200, body))
            .expect_err("bad 2xx body with Date must fail");
        assert!(
            error.message().contains("server time"),
            "{body:?}: {}",
            error.message()
        );
    }
    // A 422 with an unparseable Date header is still an explicit error.
    let error = adapter
        .parse_server_time_response(&HttpResponse {
            status: 422,
            headers: vec![(String::from("Date"), String::from("not a date"))],
            body: b"failed".to_vec(),
        })
        .expect_err("unparseable date");
    assert!(
        error.message().contains("Date header"),
        "{}",
        error.message()
    );
}

#[test]
fn deribit_excludes_options_and_expired_and_lists_spot_perps_and_futures() {
    // Synthetic provider-shaped payload: open spot, perpetual and dated future, plus
    // excluded options, combos, expired and inactive instruments. No real venue data.
    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": [
            {"instrument_name": "BTC-PERPETUAL", "kind": "future", "state": "open", "is_active": true,
             "instrument_type": "reversed", "contract_size": 10.0},
            {"instrument_name": "BTC-1JAN28", "kind": "future", "state": "open", "is_active": true,
             "instrument_type": "reversed", "contract_size": 10.0,
             "expiration_timestamp": 1830326400000i64},
            {"instrument_name": "BTC-27MAR26", "kind": "future", "state": "open", "is_active": true},
            {"instrument_name": "BTC-27MAR26-100000-C", "kind": "option", "state": "open", "is_active": true},
            {"instrument_name": "AVAX_USDC-31DEC26-4d8-C", "kind": "option", "state": "open", "is_active": true},
            {"instrument_name": "BTC-27MAR26-50000-P", "kind": "option", "state": "closed", "is_active": true},
            {"instrument_name": "ETH-27MAR26-3000-C", "kind": "option", "state": "open", "is_active": false},
            {"instrument_name": "BTC_USDC", "kind": "spot", "state": "open", "is_active": true,
             "instrument_type": "linear", "contract_size": 1e-8},
            {"instrument_name": "BTC-27MAR26-C", "kind": "option_combo", "state": "open", "is_active": true}
        ]
    })
    .to_string();
    let (server, requests) = fixture_http_server(&[&payload]);
    let adapter = adapter_with_endpoints("deribit", &server.url("http", ""));
    let symbols = adapter
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("deribit discovery");
    let listed: Vec<&str> = symbols.iter().map(|symbol| symbol.symbol()).collect();
    assert_eq!(listed, vec!["BTC-1JAN28", "BTC-PERPETUAL", "BTC_USDC"]);
    assert_discovery_contract("deribit", adapter.as_ref(), &symbols);
    let spot = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "BTC_USDC")
        .expect("spot");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.description(), "BTC / USDC");
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    let future = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "BTC-1JAN28")
        .expect("dated future");
    assert_eq!(future.description(), "BTC 1JAN28 Future");
    assert_eq!(future.market_type(), MarketType::Future);
    assert_eq!(
        future.expiry(),
        Some(Expiry::parse("2028-01-01").expect("expiry"))
    );
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 1);
    assert!(
        recorded[0].target.contains("currency=any&expired=false"),
        "all unexpired kinds must be fetched: {}",
        recorded[0].target
    );
    assert!(
        !recorded[0].target.contains("kind="),
        "kind filter would truncate the options book: {}",
        recorded[0].target
    );
}

#[test]
fn paginated_venues_collect_more_than_old_page_cap_and_large_catalogs() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    // 36 Bybit cursor pages (9,000 symbols) exceeds the old 32-page limit.
    let bybit_pages: Vec<String> = (0..36)
        .map(|page| {
            let list: Vec<serde_json::Value> = (0..250)
                .map(|row| {
                    let index = page * 250 + row;
                    serde_json::json!({
                        "symbol": format!("SYM{index:05}USDT"),
                        "baseCoin": format!("SYM{index:05}"),
                        "quoteCoin": "USDT",
                        "status": "Trading"
                    })
                })
                .collect();
            let next = if page + 1 < 36 {
                serde_json::Value::String(format!("cursor-page-{}", page + 1))
            } else {
                serde_json::Value::Null
            };
            serde_json::json!({
                "retCode": 0,
                "retMsg": "OK",
                "result": {"list": list, "nextPageCursor": next}
            })
            .to_string()
        })
        .collect();
    let pages: Vec<&str> = bybit_pages.iter().map(String::as_str).collect();
    let (server, requests) = fixture_http_server(&pages);
    let adapter =
        BybitAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1").expect("bybit");
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("40 Bybit pages");
    assert_eq!(symbols.len(), 9_000);
    assert_eq!(symbols.first().map(|s| s.symbol()), Some("SYM00000USDT"));
    assert_eq!(symbols.last().map(|s| s.symbol()), Some("SYM08999USDT"));
    assert_eq!(requests.lock().expect("requests").len(), 36);
    // Spot-check the discovery contract on a representative slice.
    let sample: Vec<_> = symbols.iter().step_by(997).cloned().collect();
    assert_discovery_contract("bybit", &adapter, &sample);
    drop(server);

    // 50 Coinbase cursor pages (12,500 symbols) exercises a large catalog end-to-end.
    let coinbase_pages: Vec<String> = (0..50)
        .map(|page| {
            let products: Vec<serde_json::Value> = (0..250)
                .map(|row| {
                    let index = page * 250 + row;
                    serde_json::json!({
                        "product_id": format!("SYM{index:05}-USD"),
                        "base_currency_id": format!("SYM{index:05}"),
                        "quote_currency_id": "USD",
                        "status": "online",
                        "trading_disabled": false
                    })
                })
                .collect();
            let pagination = if page + 1 < 50 {
                serde_json::json!({
                    "next_cursor": format!("cursor-page-{}", page + 1),
                    "has_next": true
                })
            } else {
                serde_json::json!({"next_cursor": "", "has_next": false})
            };
            serde_json::json!({"products": products, "pagination": pagination}).to_string()
        })
        .collect();
    let pages: Vec<&str> = coinbase_pages.iter().map(String::as_str).collect();
    let (server, requests) = fixture_http_server(&pages);
    let adapter = CoinbaseAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("coinbase");
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("100 Coinbase pages");
    assert_eq!(symbols.len(), 12_500);
    assert_eq!(symbols.first().map(|s| s.symbol()), Some("SYM00000-USD"));
    assert_eq!(symbols.last().map(|s| s.symbol()), Some("SYM12499-USD"));
    assert_eq!(requests.lock().expect("requests").len(), 50);
    let sample: Vec<_> = symbols.iter().step_by(2491).cloned().collect();
    assert_discovery_contract("coinbase", &adapter, &sample);
}

#[test]
fn extended_quote_assets_expose_all_mappable_tradable_pairs() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    // Binance: overlapping USD/USD1/USDS suffixes and additional fiat quotes.
    let binance = serde_json::json!({"symbols": [
        {"symbol": "BTCUSD1", "status": "TRADING", "baseAsset": "BTC", "quoteAsset": "USD1", "isSpotTradingAllowed": true},
        {"symbol": "ETHUSDS", "status": "TRADING", "baseAsset": "ETH", "quoteAsset": "USDS", "isSpotTradingAllowed": true},
        {"symbol": "SOLAED", "status": "TRADING", "baseAsset": "SOL", "quoteAsset": "AED", "isSpotTradingAllowed": true},
        {"symbol": "XAAAUSDT", "status": "BREAK", "baseAsset": "XAAA", "quoteAsset": "USDT", "isSpotTradingAllowed": true}
    ]})
    .to_string();
    let (server, _requests) = fixture_http_server(&[&binance]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""));
    let symbols = adapter.fetch_symbols(&client, &cancel).expect("binance");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["BTCUSD1", "ETHUSDS", "SOLAED"]
    );
    assert_eq!(
        symbols[0].display_name(),
        "BTC/USD1",
        "longest quote suffix must win"
    );
    assert_discovery_contract("binance", adapter.as_ref(), &symbols);
    drop(server);

    // Bybit: overlapping USD/USD1/USDE suffixes.
    let bybit = serde_json::json!({
        "retCode": 0,
        "result": {"list": [
            {"symbol": "BTCUSD1", "baseCoin": "BTC", "quoteCoin": "USD1", "status": "Trading"},
            {"symbol": "ETHUSDE", "baseCoin": "ETH", "quoteCoin": "USDE", "status": "Trading"},
            {"symbol": "SOLAED", "baseCoin": "SOL", "quoteCoin": "AED", "status": "Trading"}
        ], "nextPageCursor": ""}
    })
    .to_string();
    let (server, _requests) = fixture_http_server(&[&bybit]);
    let adapter = adapter_with_endpoints("bybit", &server.url("http", ""));
    let symbols = adapter.fetch_symbols(&client, &cancel).expect("bybit");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["BTCUSD1", "ETHUSDE", "SOLAED"]
    );
    assert_eq!(symbols[0].display_name(), "BTC/USD1");
    assert_discovery_contract("bybit", adapter.as_ref(), &symbols);
    drop(server);

    // Kraken: additional fiat and stablecoin quotes while preserving common *USD splits.
    let kraken = serde_json::json!({"error": [], "result": {
        "XAAAAUD": {"altname": "XAAAAUD", "wsname": "XAAA/AUD", "status": "online"},
        "XAAAEURC": {"altname": "XAAAEURC", "wsname": "XAAA/EURC", "status": "online"},
        "ADAUSD": {"altname": "ADAUSD", "wsname": "ADA/USD", "status": "online"},
        "XXBTZUSD": {"altname": "XBTUSD", "wsname": "XBT/USD", "status": "online"},
        "XBBBCAD": {"altname": "XBBBCAD", "wsname": "XBBB/CAD", "status": "post_only"}
    }})
    .to_string();
    let (server, _requests) = fixture_http_server(&[&kraken]);
    let adapter = adapter_with_endpoints("kraken", &server.url("http", ""));
    let symbols = adapter.fetch_symbols(&client, &cancel).expect("kraken");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["ADAUSD", "XAAAAUD", "XAAAEURC", "XBTUSD"]
    );
    assert_eq!(symbols[1].quote(), "AUD");
    assert_eq!(symbols[2].quote(), "EURC");
    assert_discovery_contract("kraken", adapter.as_ref(), &symbols);
}
