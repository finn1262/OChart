//! Kraken spot, PF perpetual and FF dated futures integration tests.
//!
//! Deterministic tests use synthetic provider-shaped payloads and local loopback mock
//! servers; no real venue data is committed. The opt-in live smoke runs only with
//! OCHART_LIVE_SMOKE=1:
//!
//!   OCHART_LIVE_SMOKE=1 cargo test -p ochart-adapters --test kraken_markets -- --ignored --nocapture

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{TestRequest, TestServer, read_http_request, respond};
use ochart_adapters::{ContractStyle, Expiry, KrakenAdapter, MarketType, VenueAdapter, VolumeUnit};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, HttpClient, WsMessage};
use serde_json::{Value, json};

const T0: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const AS_OF: i64 = T0 + 9 * MINUTE + 30_000;

fn key(market: MarketType, symbol: &str, expiry: Option<Expiry>, tf: Timeframe) -> SeriesKey {
    SeriesKey::for_market("KRAKEN", market, symbol, expiry, tf).expect("series key")
}

fn utc_now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms fits i64")
}

/// Starts a path-routing loopback HTTP server for deterministic multi-endpoint tests.
fn start_routing_server(
    routes: Vec<(&'static str, String)>,
) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let routes = Arc::new(routes);
    let server = TestServer::start(move |mut stream, _handle| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        if let Ok(mut guard) = recorded.lock() {
            guard.push(request.clone());
        }
        let body = routes
            .iter()
            .find(|(path, _)| request.path() == *path)
            .map(|(_, body)| body.as_str())
            .unwrap_or("{}");
        respond(
            &mut stream,
            "200 OK",
            &[
                ("Content-Type", "application/json"),
                ("Connection", "close"),
            ],
            body.as_bytes(),
        );
    });
    (server, requests)
}

fn instruments_body() -> String {
    json!({
        "result": "success",
        "instruments": [
            {
                "symbol": "PF_XBTUSD", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "base": "BTC", "quote": "USD", "pair": "BTC:USD"
            },
            {
                "symbol": "PF_ETHUSD", "type": "flexible_futures", "contractSize": 2,
                "tradeable": true, "isExpired": false, "suspended": false,
                "base": "ETH", "quote": "USD", "pair": "ETH:USD"
            },
            {
                "symbol": "FF_XBTUSD_270326", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": "2027-03-26T08:00:00Z",
                "base": "BTC", "quote": "USD", "pair": "BTC:USD"
            },
            {
                "symbol": "FF_ETHUSD_270625", "type": "flexible_futures", "contractSize": 0.5,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": "Friday, June 25, 2027 8:00:00 AM",
                "base": "ETH", "quote": "USD", "pair": "ETH:USD"
            },
            {
                "symbol": "FF_SOLUSD_270326", "type": "flexible_futures", "contractSize": 10,
                "tradeable": false, "isExpired": false, "suspended": false,
                "lastTradingTime": "2027-03-26T08:00:00Z",
                "base": "SOL", "quote": "USD"
            },
            {
                "symbol": "FF_XBTUSD_261231", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": true, "suspended": false,
                "lastTradingTime": "2026-12-31T08:00:00Z",
                "base": "BTC", "quote": "USD"
            },
            {
                "symbol": "FF_XBTUSD_270625", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": true,
                "lastTradingTime": "2027-06-25T08:00:00Z",
                "base": "BTC", "quote": "USD"
            },
            {
                "symbol": "FF_XBTUSD_270326", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": "2027-06-25T08:00:00Z",
                "base": "BTC", "quote": "USD"
            },
            {
                "symbol": "FF_XBTUSD_270326", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": "2027-03-😀",
                "base": "BTC", "quote": "USD"
            },
            {
                "symbol": "PF_XRPUSD", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": "2027-03-26T08:00:00Z",
                "base": "XRP", "quote": "USD"
            },
            {
                "symbol": "PF_ADAUSD", "type": "flexible_futures", "contractSize": 0,
                "tradeable": true, "isExpired": false, "suspended": false,
                "base": "ADA", "quote": "USD"
            },
            {
                "symbol": "FI_XBTUSD_270326", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "base": "BTC", "quote": "USD"
            },
            {
                "symbol": "PF_DOGEUSD", "type": "spot", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "base": "DOGE", "quote": "USD"
            }
        ]
    })
    .to_string()
}

fn spot_pairs_body() -> String {
    json!({
        "error": [],
        "result": {
            "XXBTZUSD": {"altname": "XBTUSD", "wsname": "XBT/USD", "status": "online"},
            "XETHZUSD": {"altname": "ETHUSD", "wsname": "ETH/USD", "status": "online"}
        }
    })
    .to_string()
}

fn spot_time_body() -> String {
    json!({"error": [], "result": {"unixtime": 1_767_226_900, "rfc1123": "Thu, 01 Jan 26 00:18:20 +0000"}})
        .to_string()
}

fn futures_candles_body(start: i64, step: i64, count: usize) -> String {
    let candles: Vec<Value> = (0..count)
        .map(|index| {
            let open = 49_000.0 + index as f64;
            json!({
                "time": start + index as i64 * step,
                "open": format!("{open}"),
                "high": format!("{}", open + 2.0),
                "low": format!("{}", open - 2.0),
                "close": format!("{}", open + 0.5),
                "volume": format!("{}.25", 1 + index)
            })
        })
        .collect();
    json!({"candles": candles, "more_candles": false}).to_string()
}

fn adapter(rest: &str, ws: &str) -> KrakenAdapter {
    KrakenAdapter::with_endpoints(rest, ws).expect("kraken endpoints")
}

#[test]
fn futures_discovery_filters_tradeable_and_parses_full_identity() {
    let (server, requests) = start_routing_server(vec![(
        "/derivatives/api/v3/instruments",
        instruments_body(),
    )]);
    let rest = server.url("http", "");
    let ws = server.url("ws", "/v2");
    let adapter = adapter(&rest, &ws);
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let request = adapter.futures_instruments_request().expect("request");
    assert_eq!(
        request.url().request_target(),
        "/derivatives/api/v3/instruments"
    );
    let symbols = adapter
        .fetch_futures_symbols(&client, &cancel)
        .expect("futures discovery");
    let names: Vec<&str> = symbols.iter().map(|symbol| symbol.symbol()).collect();
    assert_eq!(
        names,
        vec![
            "FF_ETHUSD_270625",
            "FF_XBTUSD_270326",
            "PF_ETHUSD",
            "PF_XBTUSD"
        ]
    );
    assert_eq!(requests.lock().expect("requests").len(), 1);

    let perp = symbols
        .iter()
        .find(|s| s.symbol() == "PF_XBTUSD")
        .expect("perp");
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert_eq!(perp.expiry(), None);
    assert_eq!(perp.contract_style(), ContractStyle::Inverse);
    assert_eq!(perp.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(perp.contract_size(), Some(1.0));
    assert_eq!(perp.display_name(), "BTC/USD");
    assert_eq!(perp.description(), "BTC / USD Perpetual");
    assert_eq!(perp.venue_symbol(), "PF_XBTUSD");

    let dated = symbols
        .iter()
        .find(|s| s.symbol() == "FF_ETHUSD_270625")
        .expect("dated");
    assert_eq!(dated.market_type(), MarketType::Future);
    assert_eq!(dated.expiry(), Expiry::parse("2027-06-25").ok());
    assert_eq!(dated.contract_size(), Some(0.5));
    assert_eq!(dated.description(), "ETH / USD 2027-06-25 Future");

    // Discovery contract: every listed symbol round-trips, validates and builds requests.
    for symbol in &symbols {
        let mapped = adapter
            .canonical_symbol(symbol.symbol())
            .expect("round-trip");
        assert!(symbol.matches_canonical_identity(&mapped));
        assert_eq!(symbol.market_type(), mapped.market_type());
        assert_eq!(symbol.expiry(), mapped.expiry());
        let resolved = adapter
            .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
            .expect("canonical instrument");
        assert_eq!(resolved.contract_size(), symbol.contract_size());
        for timeframe in Timeframe::ALL {
            let series = symbol.series_key(timeframe).expect("series");
            adapter.validate_series(&series).expect("validate series");
            adapter
                .validate_live_series(&series)
                .expect("validate live series");
            adapter
                .history_request(&series, 1, None)
                .expect("history request");
            adapter
                .live_subscription(&series)
                .expect("live subscription");
        }
        let ticks = symbol
            .series_key(Timeframe::Ticks(10))
            .expect("tick series");
        adapter
            .trade_subscription(&ticks)
            .expect("trade subscription");
    }
}

#[test]
fn canonical_instrument_distinguishes_markets_and_rejects_expired_live() {
    let adapter = adapter("http://127.0.0.1:9", "ws://127.0.0.1:9/v2");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");

    let spot = adapter
        .canonical_instrument("XBTUSD", MarketType::Spot, None)
        .expect("spot");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.expiry(), None);
    assert!(
        adapter
            .canonical_instrument("PF_XBTUSD", MarketType::Spot, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("FF_XBTUSD_270326", MarketType::Spot, None)
            .is_none()
    );

    let perp = adapter
        .canonical_instrument("PF_XBTUSD", MarketType::Perpetual, None)
        .expect("perp");
    assert_eq!(perp.symbol(), "PF_XBTUSD");
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert!(
        adapter
            .canonical_instrument("PF_XBTUSD", MarketType::Perpetual, Some(expiry))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("PF_XBTUSD", MarketType::Future, Some(expiry))
            .is_none()
    );

    let future = adapter
        .canonical_instrument("FF_XBTUSD_270326", MarketType::Future, Some(expiry))
        .expect("dated");
    assert_eq!(future.expiry(), Some(expiry));
    assert!(
        adapter
            .canonical_instrument("FF_XBTUSD_270326", MarketType::Future, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument(
                "FF_XBTUSD_270326",
                MarketType::Future,
                Expiry::parse("2027-06-25").ok()
            )
            .is_none()
    );

    let spot_series = key(MarketType::Spot, "XBTUSD", None, Timeframe::M1);
    let perp_series = key(MarketType::Perpetual, "PF_XBTUSD", None, Timeframe::M1);
    let future_series = key(
        MarketType::Future,
        "FF_XBTUSD_270326",
        Some(expiry),
        Timeframe::M1,
    );
    for series in [&spot_series, &perp_series, &future_series] {
        adapter.validate_series(series).expect("validate series");
        adapter
            .validate_live_series(series)
            .expect("validate live series");
    }
    assert_ne!(spot_series.to_string(), perp_series.to_string());
    assert_ne!(perp_series.to_string(), future_series.to_string());

    let expired = key(
        MarketType::Future,
        "FF_XBTUSD_200101",
        Expiry::parse("2020-01-01").ok(),
        Timeframe::M1,
    );
    assert!(adapter.validate_live_series(&expired).is_err());
    assert!(adapter.live_subscription(&expired).is_err());
    assert!(
        adapter
            .trade_subscription(&key(
                MarketType::Future,
                "FF_XBTUSD_200101",
                Expiry::parse("2020-01-01").ok(),
                Timeframe::Ticks(10),
            ))
            .is_err()
    );
}

#[test]
fn cold_cache_canonical_instrument_never_leaks_wrong_market_type() {
    // A fresh adapter has no discovery cache: every identity request must still be filtered.
    let adapter = KrakenAdapter::new().expect("cold kraken adapter");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");
    assert!(
        adapter
            .canonical_instrument("FF_XBTUSD_270326", MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("PF_XBTUSD", MarketType::Future, Some(expiry))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("XBTUSD", MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("XBTUSD", MarketType::Future, Some(expiry))
            .is_none()
    );
    assert_eq!(
        adapter
            .canonical_instrument("PF_XBTUSD", MarketType::Perpetual, None)
            .expect("perp")
            .market_type(),
        MarketType::Perpetual
    );
    assert_eq!(
        adapter
            .canonical_instrument("FF_XBTUSD_270326", MarketType::Future, Some(expiry))
            .expect("dated")
            .expiry(),
        Some(expiry)
    );
}

#[test]
fn malformed_utf8_last_trading_time_does_not_panic() {
    let adapter = adapter("http://127.0.0.1:9", "ws://127.0.0.1:9/v2");
    for bad in ["2027-03-😀", "2027-03-😀T08:00:00Z", "😀😀😀😀"] {
        let body = json!({
            "result": "success",
            "instruments": [{
                "symbol": "FF_XBTUSD_270326", "type": "flexible_futures", "contractSize": 1,
                "tradeable": true, "isExpired": false, "suspended": false,
                "lastTradingTime": bad, "base": "BTC", "quote": "USD"
            }]
        })
        .to_string();
        let symbols = adapter
            .parse_futures_instruments(body.as_bytes())
            .expect("parse untrusted payload without panic");
        assert!(symbols.is_empty(), "malformed date must be ignored: {bad}");
    }
}

#[test]
fn futures_history_requests_and_parsing_for_perp_and_dated() {
    let perp_body = futures_candles_body(T0, MINUTE, 5);
    let dated_body = futures_candles_body(T0, HOUR, 3);
    let (server, requests) = start_routing_server(vec![
        ("/api/charts/v1/trade/PF_XBTUSD/1m", perp_body.clone()),
        (
            "/api/charts/v1/trade/FF_XBTUSD_270326/1h",
            dated_body.clone(),
        ),
    ]);
    let adapter = adapter(&server.url("http", ""), &server.url("ws", "/v2"));
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let expiry = Expiry::parse("2027-03-26").expect("expiry");

    let perp = key(MarketType::Perpetual, "PF_XBTUSD", None, Timeframe::M1);
    let request = adapter
        .history_request(&perp, 5, Some(AS_OF))
        .expect("perp request");
    assert_eq!(
        request.url().request_target(),
        format!(
            "/api/charts/v1/trade/PF_XBTUSD/1m?from={}&to={}",
            AS_OF / 1_000 - 6 * 60,
            AS_OF / 1_000
        )
    );
    let updates = adapter
        .fetch_history(&client, &perp, 5, Some(AS_OF), &cancel)
        .expect("perp history");
    let closed: Vec<_> = updates
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some(*bar),
            BarUpdate::Forming(..) => None,
        })
        .collect();
    assert_eq!(closed.len(), 5);
    assert_eq!(closed[0].time(), T0);
    assert_eq!(closed[0].open(), 49_000.0);
    assert_eq!(closed[0].volume(), 1.25);
    assert_eq!(closed[4].time(), T0 + 4 * MINUTE);
    assert_eq!(updates.iter().filter(|u| u.is_forming()).count(), 0);

    let future = key(
        MarketType::Future,
        "FF_XBTUSD_270326",
        Some(expiry),
        Timeframe::H1,
    );
    let request = adapter
        .history_request(&future, 3, Some(T0 + 3 * HOUR))
        .expect("dated request");
    assert_eq!(
        request.url().request_target(),
        format!(
            "/api/charts/v1/trade/FF_XBTUSD_270326/1h?from={}&to={}",
            T0 / 1_000 - 3_600,
            (T0 + 3 * HOUR) / 1_000
        )
    );
    let updates = adapter
        .fetch_history(&client, &future, 3, Some(T0 + 3 * HOUR), &cancel)
        .expect("dated history");
    let closed: Vec<_> = updates
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some(*bar),
            BarUpdate::Forming(..) => None,
        })
        .collect();
    assert_eq!(closed.len(), 3);
    assert_eq!(closed[0].time(), T0);
    assert_eq!(closed[2].time(), T0 + 2 * HOUR);
    assert_eq!(closed[2].close(), 49_002.5);
    assert_eq!(requests.lock().expect("requests").len(), 2);

    // Depth cap is explicit and market-agnostic (720), so over-cap requests are
    // rejected for both spot and futures instead of silently truncated.
    let spot = key(MarketType::Spot, "XBTUSD", None, Timeframe::M1);
    assert!(adapter.history_request(&spot, 721, None).is_err());
    assert!(adapter.history_request(&spot, 720, None).is_ok());
    assert!(
        adapter
            .fetch_history(&client, &spot, 721, None, &cancel)
            .is_err()
    );
    assert!(adapter.history_request(&perp, 721, None).is_err());
    assert!(adapter.history_request(&perp, 720, None).is_ok());
    assert!(
        adapter
            .fetch_history(&client, &perp, 721, None, &cancel)
            .is_err()
    );
    assert_eq!(adapter.max_history_bars(Timeframe::M1), 720);
    assert_eq!(adapter.max_history_bars(Timeframe::W1), 720);

    // A candle whose bucket is still open is marked forming.
    let now_minute = (utc_now_ms() / MINUTE) * MINUTE;
    let live_body = futures_candles_body(now_minute - MINUTE, MINUTE, 2);
    let parsed = adapter
        .parse_history(&perp, live_body.as_bytes())
        .expect("parse");
    assert_eq!(parsed.len(), 2);
    assert!(matches!(parsed[0], BarUpdate::Closed(..)));
    assert!(matches!(parsed[1], BarUpdate::Forming(..)));

    for bad in [
        "",
        "{}",
        r#"{"result":"error","instruments":[]}"#,
        r#"{"candles":"bad"}"#,
        r#"{"candles":[{}]}"#,
        r#"{"candles":[{"time":1767225600000,"open":1,"high":0.5,"low":2,"close":1,"volume":1}]}"#,
        r#"{"candles":[{"time":"bad","open":1,"high":2,"low":0.5,"close":1,"volume":1}]}"#,
    ] {
        assert!(
            adapter.parse_history(&perp, bad.as_bytes()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn futures_live_ohlc_subscriptions_and_frames() {
    let adapter = adapter("http://127.0.0.1:9", "ws://127.0.0.1:9/v2");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");
    let perp = key(MarketType::Perpetual, "PF_XBTUSD", None, Timeframe::M1);
    let future = key(
        MarketType::Future,
        "FF_XBTUSD_270326",
        Some(expiry),
        Timeframe::H1,
    );

    let perp_sub = adapter.live_subscription(&perp).expect("perp sub");
    assert_eq!(perp_sub.ws_url.to_string(), "ws://127.0.0.1:9/v2");
    assert_eq!(
        perp_sub.subscribe_messages,
        vec![
            r#"{"method":"subscribe","params":{"channel":"ohlc","asset_class":"derivatives","symbol":["PF_XBTUSD"],"interval":1}}"#
        ]
    );
    assert_eq!(perp_sub.keepalive_interval_ms, Some(30_000));
    assert_eq!(adapter.keepalive_message(), Some(r#"{"method":"ping"}"#));

    let future_sub = adapter.live_subscription(&future).expect("future sub");
    assert_eq!(
        future_sub.subscribe_messages,
        vec![
            r#"{"method":"subscribe","params":{"channel":"ohlc","asset_class":"derivatives","symbol":["FF_XBTUSD_270326"],"interval":60}}"#
        ]
    );

    let snapshot = json!({
        "channel": "ohlc",
        "type": "snapshot",
        "timestamp": "2026-01-01T00:09:30.000000000Z",
        "data": [
            {"symbol": "PF_XBTUSD", "open": 49000, "high": 49010, "low": 48990, "close": 49005,
             "volume": 1.5, "trades": 5, "interval": 1,
             "interval_begin": "2026-01-01T00:07:00.000000000Z", "timestamp": "2026-01-01T00:08:00.000000000Z"},
            {"symbol": "PF_XBTUSD", "open": 49005, "high": 49015, "low": 49000, "close": 49010,
             "volume": 2.5, "trades": 6, "interval": 1,
             "interval_begin": "2026-01-01T00:08:00.000000000Z", "timestamp": "2026-01-01T00:09:00.000000000Z"},
            {"symbol": "PF_XBTUSD", "open": 49010, "high": 49020, "low": 49005, "close": 49015,
             "volume": 3.5, "trades": 7, "interval": 1,
             "interval_begin": "2026-01-01T00:09:00.000000000Z", "timestamp": "2026-01-01T00:10:00.000000000Z"}
        ]
    })
    .to_string();
    let first = adapter
        .handle_ws_message(&perp, &snapshot)
        .expect("snapshot");
    assert_eq!(first.len(), 3);
    assert!(
        matches!(&first[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 7 * MINUTE && bar.volume() == 1.5)
    );
    assert!(matches!(&first[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 8 * MINUTE));
    assert!(matches!(&first[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 9 * MINUTE));

    let update = json!({
        "channel": "ohlc",
        "type": "update",
        "data": [{
            "symbol": "PF_XBTUSD", "open": 49015, "high": 49030, "low": 49010, "close": 49025,
            "volume": 4.25, "trades": 9, "interval": 1,
            "interval_begin": "2026-01-01T00:10:00.000000000Z", "timestamp": "2026-01-01T00:11:00.000000000Z"
        }]
    })
    .to_string();
    let second = adapter.handle_ws_message(&perp, &update).expect("rollover");
    assert_eq!(second.len(), 2);
    assert!(
        matches!(&second[0], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE && bar.close() == 49015.0)
    );
    assert!(
        matches!(&second[1], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE && bar.close() == 49025.0)
    );

    // Unrelated symbols, wrong intervals, acks, status frames and pong are ignored.
    for ignored in [
        r#"{"method":"subscribe","success":true,"result":{"channel":"ohlc","symbol":"PF_XBTUSD"}}"#,
        r#"{"channel":"status","type":"update","data":[{"api_version":"v2"}]}"#,
        r#"{"method":"pong"}"#,
        "pong",
        r#"{"channel":"ohlc","type":"update","data":[{"symbol":"PF_ETHUSD","open":1,"high":2,"low":0.5,"close":1,"volume":1,"interval":1,"interval_begin":"2026-01-01T00:10:00Z"}]}"#,
        r#"{"channel":"ohlc","type":"update","data":[{"symbol":"PF_XBTUSD","open":1,"high":2,"low":0.5,"close":1,"volume":1,"interval":5,"interval_begin":"2026-01-01T00:10:00Z"}]}"#,
    ] {
        assert!(
            adapter
                .handle_ws_message(&perp, ignored)
                .expect("ignored frame")
                .is_empty(),
            "{ignored}"
        );
    }
    assert!(
        adapter
            .handle_ws_message(
                &perp,
                r#"{"method":"subscribe","success":false,"error":"Unknown symbol"}"#
            )
            .is_err()
    );

    let dated_snapshot = json!({
        "channel": "ohlc",
        "type": "snapshot",
        "timestamp": "2026-01-01T09:30:00.000000000Z",
        "data": [
            {"symbol": "FF_XBTUSD_270326", "open": 49000, "high": 49010, "low": 48990, "close": 49005,
             "volume": 1.5, "trades": 5, "interval": 60,
             "interval_begin": "2026-01-01T07:00:00.000000000Z", "timestamp": "2026-01-01T08:00:00.000000000Z"},
            {"symbol": "FF_XBTUSD_270326", "open": 49005, "high": 49015, "low": 49000, "close": 49010,
             "volume": 2.5, "trades": 6, "interval": 60,
             "interval_begin": "2026-01-01T08:00:00.000000000Z", "timestamp": "2026-01-01T09:00:00.000000000Z"},
            {"symbol": "FF_XBTUSD_270326", "open": 49010, "high": 49020, "low": 49005, "close": 49015,
             "volume": 3.5, "trades": 7, "interval": 60,
             "interval_begin": "2026-01-01T09:00:00.000000000Z", "timestamp": "2026-01-01T10:00:00.000000000Z"}
        ]
    })
    .to_string();
    let dated_updates = adapter
        .handle_ws_message(&future, &dated_snapshot)
        .expect("dated snapshot");
    assert_eq!(dated_updates.len(), 3);
    assert!(matches!(&dated_updates[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 9 * HOUR));
    assert!(
        adapter
            .handle_ws_message(&perp, &dated_snapshot)
            .expect("other symbol")
            .is_empty()
    );
}

#[test]
fn futures_trade_stream_works_and_rest_trade_history_is_rejected() {
    let adapter = adapter("http://127.0.0.1:9", "ws://127.0.0.1:9/v2");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");
    let perp_ticks = key(
        MarketType::Perpetual,
        "PF_XBTUSD",
        None,
        Timeframe::Ticks(10),
    );
    let future_ticks = key(
        MarketType::Future,
        "FF_XBTUSD_270326",
        Some(expiry),
        Timeframe::Ticks(10),
    );

    let perp_sub = adapter
        .trade_subscription(&perp_ticks)
        .expect("perp trade sub");
    assert_eq!(perp_sub.ws_url.to_string(), "ws://127.0.0.1:9/v2");
    assert_eq!(
        perp_sub.subscribe_messages,
        vec![
            r#"{"method":"subscribe","params":{"channel":"trade","asset_class":"derivatives","symbol":["PF_XBTUSD"],"snapshot":false}}"#
        ]
    );
    let future_sub = adapter
        .trade_subscription(&future_ticks)
        .expect("future trade sub");
    assert_eq!(
        future_sub.subscribe_messages,
        vec![
            r#"{"method":"subscribe","params":{"channel":"trade","asset_class":"derivatives","symbol":["FF_XBTUSD_270326"],"snapshot":false}}"#
        ]
    );

    let frame = json!({
        "channel": "trade",
        "type": "update",
        "data": [{
            "symbol": "PF_XBTUSD", "side": "buy", "price": 49000, "qty": 0.25,
            "ord_type": "limit", "trade_id": 12345,
            "timestamp": "2026-01-01T00:09:31.123456789Z"
        }]
    })
    .to_string();
    let trades = adapter
        .parse_ws_trades(&perp_ticks, &frame)
        .expect("ws trades");
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].time(), T0 + 9 * MINUTE + 31_123);
    assert_eq!(trades[0].price(), 49_000.0);
    assert_eq!(trades[0].quantity(), 0.25);
    assert_eq!(trades[0].id(), Some("12345"));
    assert!(
        adapter
            .parse_ws_trades(&perp_ticks, &frame.replace("PF_XBTUSD", "PF_ETHUSD"))
            .expect("other symbol")
            .is_empty()
    );
    assert!(
        adapter
            .parse_ws_trades(
                &future_ticks,
                &frame.replace("PF_XBTUSD", "FF_XBTUSD_270326")
            )
            .expect("dated trades")
            .len()
            == 1
    );
    assert!(
        adapter
            .parse_ws_trades(&perp_ticks, &frame.replace(r#""buy""#, r#""hold""#))
            .is_err()
    );
    assert!(
        adapter
            .trade_history_request(&perp_ticks, 10, None)
            .is_err()
    );
    assert!(adapter.parse_trade_history(&perp_ticks, b"{}").is_err());
    // Spot trade handling remains unchanged.
    let spot_ticks = key(MarketType::Spot, "XBTUSD", None, Timeframe::Ticks(10));
    let spot_sub = adapter
        .trade_subscription(&spot_ticks)
        .expect("spot trade sub");
    assert_eq!(
        spot_sub.subscribe_messages,
        vec![
            r#"{"method":"subscribe","params":{"channel":"trade","symbol":["BTC/USD"],"snapshot":false}}"#
        ]
    );
}

#[test]
fn combined_discovery_and_server_time_work_for_all_markets() {
    let (server, requests) = start_routing_server(vec![
        ("/0/public/AssetPairs", spot_pairs_body()),
        ("/0/public/Time", spot_time_body()),
        ("/derivatives/api/v3/instruments", instruments_body()),
    ]);
    let adapter = adapter(&server.url("http", ""), &server.url("ws", "/v2"));
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let server_time = adapter
        .fetch_server_time(&client, &cancel)
        .expect("server time");
    assert_eq!(server_time, 1_767_226_900_000);
    // Custom mock endpoints keep single-request spot discovery for the legacy seven-venue
    // discovery contract; fetch_all_symbols explicitly spans both hosts.
    let spot_only = adapter
        .fetch_symbols(&client, &cancel)
        .expect("spot symbols");
    assert_eq!(spot_only.len(), 2);
    let symbols = adapter
        .fetch_all_symbols(&client, &cancel)
        .expect("all symbols");
    let names: Vec<&str> = symbols.iter().map(|symbol| symbol.symbol()).collect();
    assert_eq!(
        names,
        vec![
            "ETHUSD",
            "FF_ETHUSD_270625",
            "FF_XBTUSD_270326",
            "PF_ETHUSD",
            "PF_XBTUSD",
            "XBTUSD"
        ]
    );
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[1].path(), "/0/public/AssetPairs");
    assert_eq!(recorded[2].path(), "/0/public/AssetPairs");
    assert_eq!(recorded[3].path(), "/derivatives/api/v3/instruments");
}

/// Opt-in live smoke against Kraken spot, PF_XBTUSD perpetual and an active FF dated future.
///
/// Verifies discovery, server clock, REST M1 history, Unified WS ohlc updates and live trade
/// handling for every market. Prints counts only - never prices, payloads or venue data files.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_kraken_markets() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        println!("SKIP live_smoke_kraken_markets: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = KrakenAdapter::new().expect("kraken adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let server_time = adapter
        .fetch_server_time(&client, &cancel)
        .expect("server time");
    let skew = (server_time - utc_now_ms()).abs();
    assert!(skew < 120_000, "implausible server clock skew {skew} ms");

    let all = adapter
        .fetch_symbols(&client, &cancel)
        .expect("fetch_symbols spans spot + futures");
    assert!(all.iter().any(|s| s.market_type() == MarketType::Spot));
    assert!(all.iter().any(|s| s.market_type() == MarketType::Perpetual));
    assert!(all.iter().any(|s| s.market_type() == MarketType::Future));
    let spot = all
        .iter()
        .find(|s| s.symbol() == "XBTUSD" && s.market_type() == MarketType::Spot)
        .expect("spot XBTUSD");
    let perp = all
        .iter()
        .find(|s| s.symbol() == "PF_XBTUSD" && s.market_type() == MarketType::Perpetual)
        .expect("PF_XBTUSD perpetual");
    let dated = all
        .iter()
        .find(|s| s.symbol() == "FF_XBTUSD_270326" && s.market_type() == MarketType::Future)
        .or_else(|| {
            all.iter().find(|s| {
                s.market_type() == MarketType::Future
                    && s.expiry()
                        .is_some_and(|expiry| !expiry.is_expired_at(utc_now_ms()))
            })
        })
        .expect("active FF dated future");
    assert!(
        all.len() > 200,
        "complete spot + futures catalog should list hundreds of instruments"
    );
    assert_eq!(perp.contract_style(), ContractStyle::Inverse);
    assert_eq!(perp.volume_unit(), VolumeUnit::BaseAsset);
    assert!(dated.expiry().is_some());

    let expired = key(
        MarketType::Future,
        "FF_XBTUSD_200101",
        Expiry::parse("2020-01-01").ok(),
        Timeframe::M1,
    );
    assert!(
        adapter.validate_live_series(&expired).is_err(),
        "expired contract must be rejected on live"
    );

    let mut counts: Vec<String> = Vec::new();
    for symbol in [spot, perp, dated] {
        let m1 = symbol.series_key(Timeframe::M1).expect("m1 series");
        let updates = adapter
            .fetch_history(&client, &m1, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{}: M1 history failed: {error}", symbol.symbol()));
        let closed = updates
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .count();
        let forming = updates.iter().filter(|u| u.is_forming()).count();
        assert!(closed > 0, "{}: no closed M1 bars", symbol.symbol());
        for update in &updates {
            assert_eq!(update.series(), &m1);
        }

        let sub = adapter.live_subscription(&m1).unwrap_or_else(|error| {
            panic!("{}: live subscription failed: {error}", symbol.symbol())
        });
        let (ws_updates, ws_messages) = read_ws_until(&sub, &m1, |series, message| {
            adapter
                .handle_ws_message(series, message)
                .map(|updates| vec![updates.len()])
        });
        assert!(
            ws_updates > 0,
            "{}: no ohlc updates after {ws_messages} WS messages",
            symbol.symbol()
        );

        let tick = symbol
            .series_key(Timeframe::Ticks(10))
            .expect("tick series");
        let trade_sub = adapter.trade_subscription(&tick).unwrap_or_else(|error| {
            panic!("{}: trade subscription failed: {error}", symbol.symbol())
        });
        let (trades, trade_messages) = read_ws_until(&trade_sub, &tick, |series, message| {
            adapter
                .parse_ws_trades(series, message)
                .map(|trades| vec![trades.len()])
        });
        // Dated futures can be thinly traded: the subscription and parser are verified,
        // but a bounded window may legitimately see zero prints on an illiquid contract.
        if symbol.market_type() != MarketType::Future {
            assert!(
                trades > 0,
                "{}: no live trades after {trade_messages} WS messages",
                symbol.symbol()
            );
        }
        counts.push(format!(
            "{}({}):rest_closed={closed},forming={forming},ohlc_updates={ws_updates},trades={trades}",
            symbol.symbol(),
            symbol.market_type().id()
        ));
    }
    println!(
        "LIVE KRAKEN MARKETS OK symbols={} server_time_ms={server_time} {}",
        all.len(),
        counts.join(" | ")
    );
}

fn read_ws_until<F>(
    sub: &ochart_adapters::LiveSubscription,
    series: &SeriesKey,
    mut parse: F,
) -> (usize, usize)
where
    F: FnMut(&SeriesKey, &str) -> Result<Vec<usize>, ochart_sdk::AdapterError>,
{
    let cancel = CancelToken::new();
    let cancel_thread = cancel.clone();
    let guard = std::thread::spawn(move || {
        for _ in 0..200 {
            if cancel_thread.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_thread.cancel();
    });
    let mut socket = sub
        .open(12_000, &cancel)
        .unwrap_or_else(|error| panic!("{}: WS connect failed: {error}", series));
    let deadline = Instant::now() + Duration::from_secs(18);
    let mut messages = 0usize;
    let mut items = 0usize;
    let mut last_issue = String::new();
    while messages < 100 && items == 0 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
            Ok(Some(WsMessage::Text(text))) => {
                messages += 1;
                match parse(series, &text) {
                    Ok(values) => items += values.into_iter().sum::<usize>(),
                    Err(error) => last_issue = error.message().to_owned(),
                }
            }
            Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) => {}
            Ok(Some(WsMessage::Close { .. })) | Ok(None) => {}
            Err(error) => {
                last_issue = error.to_string();
                break;
            }
        }
    }
    cancel.cancel();
    let _ = socket.close();
    let _ = guard.join();
    if items == 0 {
        println!("WS DIAGNOSTIC {series}: messages={messages} last_issue={last_issue}");
    }
    (items, messages)
}
