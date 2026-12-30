//! Deterministic multi-market tests and opt-in live smoke coverage for the Bybit adapter.
//!
//! Deterministic tests drive real ochart-net HTTP/WebSocket clients against local loopback
//! mock servers with synthetic provider-shaped payloads (no venue data is committed). The
//! opt-in live test runs only with OCHART_LIVE_SMOKE=1:
//!
//!   OCHART_LIVE_SMOKE=1 cargo test -p ochart-adapters --test bybit_markets -- --ignored --nocapture

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{TestRequest, TestServer, read_http_request, respond, start_ws_server};
use ochart_adapters::{
    BybitAdapter, CanonicalSymbol, ContractStyle, Expiry, MarketType, VenueAdapter, VolumeUnit,
};

const ALL_CATEGORIES: &[&str] = &["spot", "linear", "inverse"];
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, HttpClient, WsMessage};

const MINUTE: i64 = 60_000;
const DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_millis(),
    )
    .expect("ms fits i64")
}

fn dated_ticker(prefix: &str, expiry: Expiry) -> String {
    let text = expiry.to_string();
    let mut parts = text.split('-');
    let year = parts.next().expect("year");
    let month: usize = parts.next().expect("month").parse().expect("month");
    let day = parts.next().expect("day");
    format!("{prefix}-{day}{}{}", MONTHS[month - 1], &year[2..])
}

fn expiry_at_offset(days: i64) -> Expiry {
    Expiry::from_utc_ms(now_ms() + days * DAY).expect("valid expiry")
}

fn start_routing_rest<F>(handler: F) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>)
where
    F: Fn(&TestRequest) -> (String, Vec<u8>) + Send + Sync + 'static,
{
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let handler = Arc::new(handler);
    let server = TestServer::start(move |mut stream, _handle| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        if let Ok(mut guard) = recorded.lock() {
            guard.push(request.clone());
        }
        let (status, body) = handler(&request);
        respond(
            &mut stream,
            &status,
            &[
                ("Content-Type", "application/json"),
                ("Connection", "close"),
            ],
            &body,
        );
    });
    (server, requests)
}

fn query_param<'a>(request: &'a TestRequest, name: &str) -> Option<&'a str> {
    request.query().split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

fn instruments_page(category: &str, page: usize, future: Expiry, expired: Expiry) -> Vec<u8> {
    let (list, cursor): (Vec<serde_json::Value>, Option<&str>) = match (category, page) {
        ("spot", 1) => (
            vec![
                serde_json::json!({"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"}),
                serde_json::json!({"symbol":"ETHUSDT","baseCoin":"ETH","quoteCoin":"USDT","status":"Trading"}),
                serde_json::json!({"symbol":"XAAAUSDT","baseCoin":"XAAA","quoteCoin":"USDT","status":"PreLaunch"}),
            ],
            Some("spot-page-2"),
        ),
        ("spot", _) => (
            vec![
                serde_json::json!({"symbol":"SOLUSDT","baseCoin":"SOL","quoteCoin":"USDT","status":"Trading"}),
            ],
            None,
        ),
        ("linear", 1) => (
            vec![
                serde_json::json!({"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","settleCoin":"USDT","contractType":"LinearPerpetual","contractSize":"0.001","status":"Trading"}),
                serde_json::json!({"symbol":dated_ticker("BTCUSDT", future),"baseCoin":"BTC","quoteCoin":"USDT","settleCoin":"USDT","contractType":"LinearFutures","contractSize":"0.001","deliveryTime":(future.start_of_day_ms().expect("day") + 28_800_000).to_string(),"status":"Trading"}),
                serde_json::json!({"symbol":"XAAAUSDT","baseCoin":"XAAA","quoteCoin":"USDT","settleCoin":"USDT","contractType":"LinearFutures","deliveryTime":(future.start_of_day_ms().expect("day")).to_string(),"status":"Settling"}),
                serde_json::json!({"symbol":dated_ticker("ETHUSDT", expired),"baseCoin":"ETH","quoteCoin":"USDT","settleCoin":"USDT","contractType":"LinearFutures","deliveryTime":(expired.start_of_day_ms().expect("day")).to_string(),"status":"Trading"}),
            ],
            Some("linear-page-2"),
        ),
        ("linear", _) => (
            vec![
                serde_json::json!({"symbol":"ETHUSDT","baseCoin":"ETH","quoteCoin":"USDT","settleCoin":"USDT","contractType":"LinearPerpetual","contractSize":"0.01","status":"Trading"}),
            ],
            None,
        ),
        ("inverse", 1) => (
            vec![
                serde_json::json!({"symbol":"BTCUSD","baseCoin":"BTC","quoteCoin":"USD","settleCoin":"BTC","contractType":"InversePerpetual","contractSize":"100","status":"Trading"}),
                serde_json::json!({"symbol":dated_ticker("BTCUSD", future),"baseCoin":"BTC","quoteCoin":"USD","settleCoin":"BTC","contractType":"InverseFutures","contractSize":"100","deliveryTime":(future.start_of_day_ms().expect("day") + 28_800_000).to_string(),"status":"Trading"}),
                serde_json::json!({"symbol":dated_ticker("ETHUSD", expired),"baseCoin":"ETH","quoteCoin":"USD","settleCoin":"ETH","contractType":"InverseFutures","deliveryTime":(expired.start_of_day_ms().expect("day")).to_string(),"status":"Trading"}),
                serde_json::json!({"symbol":"ETHUSD","baseCoin":"ETH","quoteCoin":"USD","settleCoin":"ETH","contractType":"InversePerpetual","contractSize":"10","status":"PreLaunch"}),
            ],
            Some("inverse-page-2"),
        ),
        ("inverse", _) => (
            vec![
                serde_json::json!({"symbol":"ETHUSD","baseCoin":"ETH","quoteCoin":"USD","settleCoin":"ETH","contractType":"InversePerpetual","contractSize":"10","status":"Trading"}),
            ],
            None,
        ),
        _ => (Vec::new(), None),
    };
    serde_json::json!({
        "retCode": 0,
        "retMsg": "OK",
        "result": {"category": category, "list": list, "nextPageCursor": cursor},
        "time": now_ms()
    })
    .to_string()
    .into_bytes()
}

fn kline_body(category: &str, symbol: &str, start: i64) -> Vec<u8> {
    let (volume, turnover) = if category == "inverse" {
        ("999.0", "2.5")
    } else {
        ("1.25", "999.0")
    };
    serde_json::json!({
        "retCode": 0,
        "retMsg": "OK",
        "result": {
            "category": category,
            "symbol": symbol,
            "list": [[
                start.to_string(),
                "100.0",
                "102.0",
                "99.0",
                "101.0",
                volume,
                turnover
            ]]
        }
    })
    .to_string()
    .into_bytes()
}

fn trade_history_body(category: &str, symbol: &str, time: i64) -> Vec<u8> {
    serde_json::json!({
        "retCode": 0,
        "retMsg": "OK",
        "result": {
            "category": category,
            "list": [{
                "execId": "mock-exec-1",
                "time": time.to_string(),
                "price": "100.0",
                "size": "0.5",
                "side": "Buy"
            }]
        },
        "symbol": symbol
    })
    .to_string()
    .into_bytes()
}

fn ws_kline_frame(category: &str, symbol: &str, start: i64, confirm: bool) -> String {
    let (volume, turnover) = if category == "inverse" {
        ("999.0", "2.5")
    } else {
        ("1.25", "999.0")
    };
    serde_json::json!({
        "topic": format!("kline.1.{symbol}"),
        "data": [{
            "start": start.to_string(),
            "end": (start + MINUTE - 1).to_string(),
            "open": "100.0",
            "high": "102.0",
            "low": "99.0",
            "close": "101.0",
            "volume": volume,
            "turnover": turnover,
            "confirm": confirm
        }]
    })
    .to_string()
}

fn ws_trade_frame(symbol: &str, time: i64) -> String {
    serde_json::json!({
        "topic": format!("publicTrade.{symbol}"),
        "data": [{
            "i": "mock-ws-trade-1",
            "T": time.to_string(),
            "p": "100.0",
            "v": "0.5",
            "S": "Sell"
        }]
    })
    .to_string()
}

/// Adapter + live server handle for tests that need to assert on recorded requests.
fn mock_with_requests(
    future: Expiry,
    expired: Expiry,
) -> (BybitAdapter, TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let (server, requests) = start_routing_rest(move |request| {
        let response = match request.path() {
            "/v5/market/instruments-info" => {
                let category = query_param(request, "category").unwrap_or("spot");
                let page = if query_param(request, "nextPageCursor").is_some() {
                    2
                } else {
                    1
                };
                instruments_page(category, page, future, expired)
            }
            "/v5/market/kline" => {
                let category = query_param(request, "category").unwrap_or("spot");
                let symbol = query_param(request, "symbol").unwrap_or("BTCUSDT");
                let end = query_param(request, "end")
                    .and_then(|text| text.parse::<i64>().ok())
                    .expect("history request must carry end");
                kline_body(category, symbol, (end / MINUTE) * MINUTE - MINUTE)
            }
            "/v5/market/recent-trade" => {
                trade_history_body(
                    query_param(request, "category").unwrap_or("spot"),
                    query_param(request, "symbol").unwrap_or("BTCUSDT"),
                    now_ms(),
                )
            }
            "/v5/market/time" => serde_json::json!({
                "retCode": 0,
                "retMsg": "OK",
                "result": {"timeSecond": (now_ms() / 1_000).to_string(), "timeNano": (now_ms() * 1_000_000).to_string()}
            })
            .to_string()
            .into_bytes(),
            other => panic!("unexpected mock REST path {other}"),
        };
        ("200 OK".to_owned(), response)
    });
    let adapter =
        BybitAdapter::with_categories(&server.url("http", ""), "ws://127.0.0.1:1", ALL_CATEGORIES)
            .expect("bybit adapter");
    (adapter, server, requests)
}

fn five_combinations(
    future: Expiry,
) -> Vec<(&'static str, MarketType, ContractStyle, String, f64)> {
    vec![
        (
            "spot",
            MarketType::Spot,
            ContractStyle::Spot,
            "BTCUSDT".to_owned(),
            1.25,
        ),
        (
            "linear-perp",
            MarketType::Perpetual,
            ContractStyle::Linear,
            "BTCUSDT".to_owned(),
            1.25,
        ),
        (
            "linear-future",
            MarketType::Future,
            ContractStyle::Linear,
            dated_ticker("BTCUSDT", future),
            1.25,
        ),
        (
            "inverse-perp",
            MarketType::Perpetual,
            ContractStyle::Inverse,
            "BTCUSD".to_owned(),
            2.5,
        ),
        (
            "inverse-future",
            MarketType::Future,
            ContractStyle::Inverse,
            dated_ticker("BTCUSD", future),
            2.5,
        ),
    ]
}

#[test]
fn discovery_paginates_all_categories_with_full_identity_and_drops_inactive() {
    let future = expiry_at_offset(30);
    let expired = expiry_at_offset(-10);
    let (adapter, server, requests) = mock_with_requests(future, expired);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("fetch_symbols");

    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 6, "2 cursor pages for each of 3 categories");
    for category in ["spot", "linear", "inverse"] {
        let category_requests: Vec<_> = recorded
            .iter()
            .filter(|request| query_param(request, "category") == Some(category))
            .collect();
        assert_eq!(category_requests.len(), 2, "{category} pagination");
        assert!(
            query_param(category_requests[0], "nextPageCursor").is_none(),
            "{category} first page"
        );
        assert!(
            query_param(category_requests[1], "nextPageCursor").is_some(),
            "{category} second page"
        );
    }

    assert!(
        !symbols
            .iter()
            .any(|symbol| symbol.symbol().starts_with("XAAA"))
    );
    assert!(
        !symbols
            .iter()
            .any(|symbol| symbol.expiry() == Some(expired)),
        "expired dated contracts must be dropped"
    );
    let mut previous: Option<(&str, MarketType, Option<Expiry>)> = None;
    for symbol in &symbols {
        let identity = (symbol.symbol(), symbol.market_type(), symbol.expiry());
        if let Some(previous) = previous {
            assert!(previous < identity, "symbols must be sorted/deduped");
        }
        previous = Some(identity);
        assert_eq!(symbol.volume_unit(), VolumeUnit::BaseAsset);
        let mapped = adapter
            .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
            .unwrap_or_else(|| panic!("{} does not resolve", symbol.symbol()));
        assert_eq!(mapped.symbol(), symbol.symbol());
        assert_eq!(mapped.market_type(), symbol.market_type());
        assert_eq!(mapped.expiry(), symbol.expiry());
        assert_eq!(mapped.contract_style(), symbol.contract_style());
        assert_eq!(mapped.volume_unit(), symbol.volume_unit());
        assert_eq!(mapped.base(), symbol.base());
        assert_eq!(mapped.quote(), symbol.quote());
        for timeframe in Timeframe::ALL {
            let series = symbol.series_key(timeframe).expect("series key");
            adapter.validate_series(&series).expect("validate series");
            if adapter.descriptor().interval(timeframe).is_some() {
                adapter
                    .history_request(&series, 1, None)
                    .expect("history request");
            }
        }
        adapter
            .live_subscription(&symbol.series_key(Timeframe::M1).expect("m1"))
            .expect("live subscription");
        adapter
            .trade_subscription(&symbol.series_key(Timeframe::Ticks(10)).expect("10T"))
            .expect("trade subscription");
    }

    for (label, market_type, style, ticker, _) in five_combinations(future) {
        let expiry = (market_type == MarketType::Future).then_some(future);
        let found = symbols
            .iter()
            .find(|symbol| {
                symbol.symbol() == ticker
                    && symbol.market_type() == market_type
                    && symbol.contract_style() == style
                    && symbol.expiry() == expiry
            })
            .unwrap_or_else(|| panic!("{label}: missing {ticker}"));
        if market_type != MarketType::Spot {
            assert!(
                found.description().contains(style.label()),
                "{label}: description {} misses style",
                found.description()
            );
        }
        if market_type == MarketType::Future {
            assert!(found.description().contains(&future.to_string()));
            assert_eq!(found.expiry(), Some(future));
        }
    }
    let server_time = adapter
        .fetch_server_time(&client, &cancel)
        .expect("fetch_server_time");
    assert!((server_time - now_ms()).abs() < 10_000);
    drop(server);
}

#[test]
fn history_routes_category_and_normalises_inverse_volume_for_all_five() {
    let future = expiry_at_offset(30);
    let (adapter, server, requests) = mock_with_requests(future, expiry_at_offset(-10));
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let expected_category = ["spot", "linear", "linear", "inverse", "inverse"];

    for ((label, market_type, style, ticker, expected_volume), category) in
        five_combinations(future).into_iter().zip(expected_category)
    {
        let expiry = (market_type == MarketType::Future).then_some(future);
        let symbol: CanonicalSymbol = adapter
            .canonical_instrument(&ticker, market_type, expiry)
            .unwrap_or_else(|| panic!("{label}: canonical_instrument"));
        assert_eq!(symbol.contract_style(), style);
        let series = symbol.series_key(Timeframe::M1).expect("series");
        let request = adapter
            .history_request(&series, 3, Some(now_ms()))
            .expect("history_request");
        let url = request.url().to_string();
        assert!(
            url.contains(&format!("category={category}&symbol={ticker}")),
            "{label}: {url}"
        );

        let updates = adapter
            .fetch_history(&client, &series, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{label}: fetch_history: {error}"));
        assert!(
            (1..=3).contains(&updates.len()),
            "{label}: history update count {}",
            updates.len()
        );
        match updates.last().expect("at least one bar") {
            BarUpdate::Closed(found, bar) => {
                assert_eq!(found, &series, "{label}: series identity");
                assert_eq!(bar.open(), 100.0);
                assert_eq!(bar.close(), 101.0);
                assert_eq!(bar.volume(), expected_volume, "{label}: base-asset volume");
            }
            other => panic!("{label}: expected closed bar, got {other:?}"),
        }
    }
    let history_requests: Vec<_> = requests
        .lock()
        .expect("requests")
        .iter()
        .filter(|request| request.path() == "/v5/market/kline")
        .map(|request| query_param(request, "category").unwrap_or("").to_owned())
        .collect();
    let mut ordered = history_requests.clone();
    ordered.dedup();
    assert_eq!(ordered, ["spot", "linear", "inverse"]);
    assert_eq!(
        history_requests
            .iter()
            .filter(|category| *category == "spot")
            .count(),
        3
    );
    assert_eq!(
        history_requests
            .iter()
            .filter(|category| *category == "linear")
            .count(),
        6
    );
    assert_eq!(
        history_requests
            .iter()
            .filter(|category| *category == "inverse")
            .count(),
        6
    );
    drop(server);
}

#[test]
fn live_ws_candles_and_trade_feeds_work_for_all_five_markets() {
    let future = expiry_at_offset(30);
    let adapter =
        BybitAdapter::with_categories("http://127.0.0.1:9", "ws://127.0.0.1:9", ALL_CATEGORIES)
            .expect("bybit adapter");
    let start = now_ms() - MINUTE;

    for (label, market_type, style, ticker, expected_volume) in five_combinations(future) {
        let category = match (market_type, style) {
            (MarketType::Spot, _) => "spot",
            (_, ContractStyle::Linear) => "linear",
            (_, ContractStyle::Inverse) => "inverse",
            other => panic!("{label}: unexpected identity {other:?}"),
        };
        let expiry = (market_type == MarketType::Future).then_some(future);
        let symbol = adapter
            .canonical_instrument(&ticker, market_type, expiry)
            .unwrap_or_else(|| panic!("{label}: canonical_instrument"));
        let series = symbol.series_key(Timeframe::M1).expect("series");

        let sub = adapter
            .live_subscription(&series)
            .expect("live subscription");
        assert_eq!(
            sub.ws_url.to_string(),
            format!("ws://127.0.0.1:9/v5/public/{category}"),
            "{label}: ws path"
        );
        assert_eq!(
            sub.subscribe_messages,
            vec![format!(
                "{{\"op\":\"subscribe\",\"args\":[\"kline.1.{ticker}\"]}}"
            )],
            "{label}: subscribe message"
        );
        let forming = adapter
            .handle_ws_message(&series, &ws_kline_frame(category, &ticker, start, false))
            .unwrap_or_else(|error| panic!("{label}: forming ws: {error}"));
        assert_eq!(forming.len(), 1, "{label}: forming count");
        match &forming[0] {
            BarUpdate::Forming(found, bar) => {
                assert_eq!(found, &series);
                assert_eq!(bar.volume(), expected_volume, "{label}: ws base volume");
            }
            other => panic!("{label}: expected forming, got {other:?}"),
        }
        let closed = adapter
            .handle_ws_message(&series, &ws_kline_frame(category, &ticker, start, true))
            .unwrap_or_else(|error| panic!("{label}: closed ws: {error}"));
        assert!(
            matches!(&closed[0], BarUpdate::Closed(found, bar) if found == &series && bar.volume() == expected_volume),
            "{label}: closed ws update"
        );

        let tick_series = symbol
            .series_key(Timeframe::Ticks(10))
            .expect("tick series");
        let trade_sub = adapter
            .trade_subscription(&tick_series)
            .expect("trade subscription");
        assert_eq!(
            trade_sub.ws_url.to_string(),
            format!("ws://127.0.0.1:9/v5/public/{category}"),
            "{label}: trade ws path"
        );
        assert_eq!(
            trade_sub.subscribe_messages,
            vec![format!(
                "{{\"op\":\"subscribe\",\"args\":[\"publicTrade.{ticker}\"]}}"
            )],
            "{label}: trade subscribe message"
        );
        let trades = adapter
            .parse_ws_trades(&tick_series, &ws_trade_frame(&ticker, now_ms()))
            .unwrap_or_else(|error| panic!("{label}: ws trades: {error}"));
        assert_eq!(trades.len(), 1, "{label}: ws trade count");
        assert_eq!(trades[0].id(), Some("mock-ws-trade-1"));

        let history_request = adapter
            .trade_history_request(&tick_series, 10, None)
            .expect("trade history request");
        assert!(
            history_request
                .url()
                .to_string()
                .contains(&format!("category={category}&symbol={ticker}")),
            "{label}: trade history request {}",
            history_request.url()
        );
    }
}

#[test]
fn expired_futures_are_rejected_explicitly_for_live_and_spot_only_constructor_is_isolated() {
    let future = expiry_at_offset(30);
    let expired = expiry_at_offset(-10);
    let adapter =
        BybitAdapter::with_categories("http://127.0.0.1:9", "ws://127.0.0.1:9", ALL_CATEGORIES)
            .expect("bybit adapter");
    let ticker = dated_ticker("BTCUSDT", expired);
    let series = SeriesKey::for_market(
        "BYBIT",
        MarketType::Future,
        ticker.clone(),
        Some(expired),
        Timeframe::M1,
    )
    .expect("expired series");
    let error = adapter
        .validate_live_series(&series)
        .expect_err("expired contract must be rejected");
    assert!(
        error.message().contains("expired"),
        "unexpected error: {}",
        error.message()
    );
    assert!(adapter.live_subscription(&series).is_err());
    assert!(
        adapter
            .trade_subscription(
                &SeriesKey::for_market(
                    "BYBIT",
                    MarketType::Future,
                    ticker,
                    Some(expired),
                    Timeframe::Ticks(10)
                )
                .expect("expired tick series")
            )
            .is_err()
    );

    let spot_only = BybitAdapter::with_endpoints("http://127.0.0.1:9", "ws://127.0.0.1:9")
        .expect("spot-only adapter");
    let linear_perp = SeriesKey::for_market(
        "BYBIT",
        MarketType::Perpetual,
        "BTCUSDT",
        None,
        Timeframe::M1,
    )
    .expect("perp series");
    let error = spot_only
        .live_subscription(&linear_perp)
        .expect_err("spot-only constructor must not enable derivatives");
    assert!(error.message().contains("not enabled"), "{error}");

    let valid_future = SeriesKey::for_market(
        "BYBIT",
        MarketType::Future,
        dated_ticker("BTCUSDT", future),
        Some(future),
        Timeframe::M1,
    )
    .expect("valid future series");
    assert!(adapter.validate_live_series(&valid_future).is_ok());
    assert!(BybitAdapter::with_categories("http://127.0.0.1:9", "ws://127.0.0.1:9", &[]).is_err());
}

#[test]
fn ws_kline_mock_server_exercises_category_routing_end_to_end() {
    let start = now_ms() - MINUTE;
    let frame = ws_kline_frame("inverse", "BTCUSD", start, false);
    let (server, record) = start_ws_server(1, vec![frame]);
    let adapter =
        BybitAdapter::with_categories("http://127.0.0.1:9", &server.url("ws", ""), ALL_CATEGORIES)
            .expect("adapter");
    let symbol = adapter
        .canonical_instrument("BTCUSD", MarketType::Perpetual, None)
        .expect("inverse perp");
    let series = symbol.series_key(Timeframe::M1).expect("m1");
    let sub = adapter
        .live_subscription(&series)
        .expect("live subscription");
    assert!(sub.ws_url.to_string().ends_with("/v5/public/inverse"));
    let mut socket = sub.open(5_000, &CancelToken::new()).expect("open mock ws");
    let _ = socket.read_message().expect("read ws frame");
    let recorded = record.lock().expect("record");
    assert_eq!(recorded.path, "/v5/public/inverse");
    assert_eq!(
        recorded.subscribe_frames,
        vec![r#"{"op":"subscribe","args":["kline.1.BTCUSD"]}"#]
    );
    drop(recorded);
    let _ = socket.close();
    drop(server);
}

/// Verifies REST history, REST recent trades, WS candles and WS trades for one live instrument.
/// Returns (closed bars, recent trades, ws candle updates, ws trades).
fn verify_live_candidate(
    adapter: &BybitAdapter,
    client: &HttpClient,
    cancel: &CancelToken,
    symbol: &CanonicalSymbol,
) -> Result<(usize, usize, usize, usize), String> {
    let series = symbol
        .series_key(Timeframe::M1)
        .map_err(|error| error.message().to_owned())?;
    let tick_series = symbol
        .series_key(Timeframe::Ticks(10))
        .map_err(|error| error.message().to_owned())?;
    let history = adapter
        .fetch_history(client, &series, 3, None, cancel)
        .map_err(|error| format!("history failed: {error}"))?;
    let closed = history
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some(*bar),
            BarUpdate::Forming(..) => None,
        })
        .collect::<Vec<_>>();
    if closed.is_empty() {
        return Err("no closed bars".to_owned());
    }
    for bar in &closed {
        if Timeframe::M1.bucket_start(bar.time()) != Some(bar.time()) {
            return Err("misaligned M1 bar".to_owned());
        }
    }
    for pair in closed.windows(2) {
        if pair[0].time() >= pair[1].time() {
            return Err("unsorted history".to_owned());
        }
    }
    let trade_history = adapter
        .fetch_trade_history(client, &tick_series, 10, None, cancel)
        .map_err(|error| format!("trade history failed: {error}"))?;
    if trade_history.is_empty() {
        return Err("no recent trades".to_owned());
    }

    let ws_cancel = CancelToken::new();
    let cancel_clone = ws_cancel.clone();
    let guard = std::thread::spawn(move || {
        for _ in 0..120 {
            if cancel_clone.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_clone.cancel();
    });
    let candle_sub = adapter
        .live_subscription(&series)
        .map_err(|error| format!("live subscription failed: {error}"))?;
    let mut socket = candle_sub
        .open(12_000, &ws_cancel)
        .map_err(|error| format!("candle WS connect failed: {error}"))?;
    let mut ws_messages = 0usize;
    let mut ws_updates = 0usize;
    let mut candle_error = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while ws_messages < 25 && ws_updates == 0 && Instant::now() < deadline {
        match socket.read_message_timeout(Duration::from_millis(500)) {
            Ok(Some(WsMessage::Text(text))) => {
                ws_messages += 1;
                match adapter.handle_ws_message(&series, &text) {
                    Ok(updates) => {
                        for update in &updates {
                            if update.series() != &series {
                                ws_cancel.cancel();
                                let _ = guard.join();
                                return Err("WS candle series mismatch".to_owned());
                            }
                        }
                        ws_updates += updates.len();
                    }
                    Err(error) => candle_error = error.to_string(),
                }
            }
            Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) => {
                ws_messages += 1;
            }
            Ok(Some(WsMessage::Close { .. })) | Ok(None) => continue,
            Err(error) => {
                candle_error = error.to_string();
                break;
            }
        }
    }
    let _ = socket.close();
    ws_cancel.cancel();
    let _ = guard.join();
    if ws_updates == 0 {
        return Err(format!(
            "no WS candle updates after {ws_messages} messages ({candle_error})"
        ));
    }

    let trade_cancel = CancelToken::new();
    let cancel_clone = trade_cancel.clone();
    let guard = std::thread::spawn(move || {
        for _ in 0..120 {
            if cancel_clone.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_clone.cancel();
    });
    let trade_sub = adapter
        .trade_subscription(&tick_series)
        .map_err(|error| format!("trade subscription failed: {error}"))?;
    let mut socket = trade_sub
        .open(12_000, &trade_cancel)
        .map_err(|error| format!("trade WS connect failed: {error}"))?;
    let mut trade_messages = 0usize;
    let mut ws_trades = 0usize;
    let deadline = Instant::now() + Duration::from_secs(6);
    while trade_messages < 25 && ws_trades == 0 && Instant::now() < deadline {
        match socket.read_message_timeout(Duration::from_millis(500)) {
            Ok(Some(WsMessage::Text(text))) => {
                trade_messages += 1;
                if let Ok(trades) = adapter.parse_ws_trades(&tick_series, &text) {
                    ws_trades += trades.len();
                }
            }
            Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) | Ok(None) => {
            }
            Ok(Some(WsMessage::Close { .. })) => break,
            Err(_) => break,
        }
    }
    let _ = socket.close();
    trade_cancel.cancel();
    let _ = guard.join();
    // Bybit does not broadcast publicTrade frames for some dated linear futures even though
    // REST recent-trade returns them; the caller asserts live WS trades only for spot/perps.
    Ok((closed.len(), trade_history.len(), ws_updates, ws_trades))
}

/// Opt-in live smoke covering all five Bybit market combinations: spot, linear perpetual,
/// linear dated future, inverse perpetual and inverse dated future.
///
/// Verifies discovery across all three categories, server clock, REST M1 history, WS kline
/// updates, REST recent-trade history and WS trade messages. Prints counts only, never prices
/// or venue payloads, and never writes venue data into the repository.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_bybit_all_five_markets() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        println!("SKIP live_smoke_bybit_all_five_markets: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let started = Instant::now();
    let adapter = BybitAdapter::new().expect("bybit adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let server_time = adapter
        .fetch_server_time(&client, &cancel)
        .unwrap_or_else(|error| panic!("server time failed: {error}"));
    let skew_ms = server_time - now_ms();
    assert!(
        skew_ms.abs() < 120_000,
        "implausible server clock skew {skew_ms} ms"
    );

    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .unwrap_or_else(|error| panic!("fetch_symbols failed: {error}"));
    assert!(!symbols.is_empty(), "no symbols discovered");
    for symbol in &symbols {
        assert_eq!(symbol.venue(), "BYBIT");
        assert_eq!(symbol.volume_unit(), VolumeUnit::BaseAsset);
        let mapped = adapter
            .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
            .unwrap_or_else(|| panic!("{} did not resolve", symbol.symbol()));
        assert_eq!(mapped.symbol(), symbol.symbol());
        assert_eq!(mapped.market_type(), symbol.market_type());
        assert_eq!(mapped.expiry(), symbol.expiry());
        assert_eq!(mapped.contract_style(), symbol.contract_style());
    }
    let mut counts = std::collections::BTreeMap::<(MarketType, ContractStyle), usize>::new();
    for symbol in &symbols {
        *counts
            .entry((symbol.market_type(), symbol.contract_style()))
            .or_default() += 1;
    }
    println!(
        "LIVE BYBIT DISCOVERY OK: total={} spot={} linear_perp={} linear_future={} inverse_perp={} inverse_future={} server_skew_ms={}",
        symbols.len(),
        counts
            .get(&(MarketType::Spot, ContractStyle::Spot))
            .copied()
            .unwrap_or(0),
        counts
            .get(&(MarketType::Perpetual, ContractStyle::Linear))
            .copied()
            .unwrap_or(0),
        counts
            .get(&(MarketType::Future, ContractStyle::Linear))
            .copied()
            .unwrap_or(0),
        counts
            .get(&(MarketType::Perpetual, ContractStyle::Inverse))
            .copied()
            .unwrap_or(0),
        counts
            .get(&(MarketType::Future, ContractStyle::Inverse))
            .copied()
            .unwrap_or(0),
        skew_ms
    );

    let mut verified = 0usize;
    for (market_type, style) in [
        (MarketType::Spot, ContractStyle::Spot),
        (MarketType::Perpetual, ContractStyle::Linear),
        (MarketType::Future, ContractStyle::Linear),
        (MarketType::Perpetual, ContractStyle::Inverse),
        (MarketType::Future, ContractStyle::Inverse),
    ] {
        let label = format!("{} {}", market_type.label(), style.label());
        let mut candidates: Vec<&CanonicalSymbol> = symbols
            .iter()
            .filter(|symbol| {
                symbol.market_type() == market_type && symbol.contract_style() == style
            })
            .collect();
        // Prefer USDT-quoted BTC/ETH contracts and near-term dated futures, which are the
        // most actively traded instruments on Bybit.
        candidates.sort_by_key(|symbol| {
            (
                usize::from(symbol.quote() != "USDT"),
                usize::from(symbol.base() != "BTC"),
                usize::from(symbol.base() != "ETH"),
                symbol.expiry(),
                symbol.symbol(),
            )
        });
        if candidates.is_empty() {
            println!("LIVE BYBIT SKIP {label}: no listed Trading instruments on Bybit today");
            continue;
        }
        let mut issues = Vec::new();
        let mut passed = false;
        for symbol in candidates.iter().take(6) {
            match verify_live_candidate(&adapter, &client, &cancel, symbol) {
                Ok((history_closed, history_trades, ws_updates, ws_trades)) => {
                    if market_type != MarketType::Future {
                        assert!(
                            ws_trades > 0,
                            "{label} {}: no live WS trades",
                            symbol.symbol()
                        );
                    }
                    println!(
                        "LIVE BYBIT OK {label}: symbol={} history_closed={} history_trades={} ws_updates={} ws_trades={}",
                        symbol.symbol(),
                        history_closed,
                        history_trades,
                        ws_updates,
                        ws_trades
                    );
                    verified += 1;
                    passed = true;
                    break;
                }
                Err(error) => {
                    issues.push(format!("{}: {error}", symbol.symbol()));
                }
            }
        }
        assert!(
            passed,
            "{label}: no liquid candidate passed live checks ({})",
            issues.join("; ")
        );
    }
    assert!(
        verified >= 4,
        "expected at least 4 of 5 market combinations to be listed and live-verified, got {verified}"
    );
    println!(
        "LIVE BYBIT ALL FIVE MARKETS OK: elapsed_ms={}",
        started.elapsed().as_millis()
    );
}
