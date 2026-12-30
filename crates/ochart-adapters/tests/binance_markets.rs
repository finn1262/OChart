//! Deterministic multi-market Binance adapter tests plus an opt-in live smoke test.
//!
//! Spot, USDⓈ-M linear futures and COIN-M inverse futures are driven against synthetic
//! provider-shaped payloads on ephemeral loopback servers. No real venue data is committed.
//!
//! Opt-in live check (must never be run in CI gates):
//!   $env:OCHART_LIVE_SMOKE="1"
//!   cargo test -p ochart-adapters --test binance_markets -- --ignored --nocapture

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{TestRequest, TestServer, read_http_request, respond, start_ws_server};
use ochart_adapters::{
    BinanceAdapter, CanonicalSymbol, ContractStyle, Expiry, MarketType, VenueAdapter, VolumeUnit,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe, TradeSide};
use ochart_net::{CancelToken, HttpClient, WsMessage};
use serde_json::{Value, json};

const T0: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;
const DELIVERY_DATE_MS: i64 = 1_806_048_000_000; // 2027-03-26T08:00:00Z -> Expiry 2027-03-26
const EXPIRED_DELIVERY_MS: i64 = 1_764_632_000_000; // 2025-12-26T08:00:00Z
const EXPIRY: &str = "2027-03-26";
const PAST_EXPIRY: &str = "2025-12-26";

fn expiry() -> Expiry {
    Expiry::parse(EXPIRY).expect("future expiry")
}

fn past_expiry() -> Expiry {
    Expiry::parse(PAST_EXPIRY).expect("past expiry")
}

fn spot_key() -> SeriesKey {
    SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("spot key")
}

fn perpetual_key() -> SeriesKey {
    SeriesKey::for_market(
        "BINANCE",
        MarketType::Perpetual,
        "BTCUSDT",
        None,
        Timeframe::M1,
    )
    .expect("usd-m perp key")
}

fn usdm_dated_key() -> SeriesKey {
    SeriesKey::for_market(
        "BINANCE",
        MarketType::Future,
        "BTCUSDT_270326",
        Some(expiry()),
        Timeframe::M1,
    )
    .expect("usd-m dated key")
}

fn coinm_perp_key() -> SeriesKey {
    SeriesKey::for_market(
        "BINANCE",
        MarketType::Perpetual,
        "BTCUSD_PERP",
        None,
        Timeframe::M1,
    )
    .expect("coin-m perp key")
}

fn coinm_dated_key() -> SeriesKey {
    SeriesKey::for_market(
        "BINANCE",
        MarketType::Future,
        "BTCUSD_270326",
        Some(expiry()),
        Timeframe::M1,
    )
    .expect("coin-m dated key")
}

fn production_adapter() -> BinanceAdapter {
    BinanceAdapter::new().expect("production binance adapter")
}

fn mock_adapter(server: &TestServer) -> BinanceAdapter {
    let rest = server.url("http", "");
    let ws = server.url("ws", "");
    BinanceAdapter::with_market_endpoints(&rest, &ws, &rest, &ws, &rest, &ws)
        .expect("mock endpoints")
}

/// Local HTTP server routing by request path to scripted synthetic responses.
fn start_routing_server(
    routes: Vec<(&'static str, &'static str, Vec<u8>)>,
) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let routes: Arc<Vec<(String, String, Vec<u8>)>> = Arc::new(
        routes
            .into_iter()
            .map(|(path, status, body)| (path.to_owned(), status.to_owned(), body))
            .collect(),
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let server = TestServer::start(move |mut stream, _handle| {
        let Some(request) = read_http_request(&mut stream) else {
            return;
        };
        if let Ok(mut guard) = recorded.lock() {
            guard.push(request.clone());
        }
        let Some((_, status, body)) = routes.iter().find(|(path, _, _)| path == request.path())
        else {
            respond(
                &mut stream,
                "404 Not Found",
                &[
                    ("Content-Type", "application/json"),
                    ("Connection", "close"),
                ],
                br#"{"code":-1121,"msg":"Invalid symbol."}"#,
            );
            return;
        };
        respond(
            &mut stream,
            status,
            &[
                ("Content-Type", "application/json"),
                ("Connection", "close"),
            ],
            body,
        );
    });
    (server, requests)
}

fn kline_row(time: i64, open: f64, volume: &str, base_volume: Option<&str>) -> Value {
    json!([
        time,
        format!("{open}"),
        format!("{}", open + 2.0),
        format!("{}", open - 1.0),
        format!("{}", open + 0.5),
        volume,
        time + MINUTE - 1,
        base_volume.unwrap_or("1000"),
        42,
        "0",
        "0",
        "0"
    ])
}

fn klines_body(volume: &str, base_volume: Option<&str>) -> Vec<u8> {
    let rows = (0..3)
        .map(|index| {
            kline_row(
                T0 + index * MINUTE,
                100.0 + index as f64,
                volume,
                base_volume,
            )
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&Value::Array(rows)).expect("klines json")
}

fn spot_exchange_info() -> Vec<u8> {
    json!({
        "symbols": [
            {
                "symbol": "BTCUSDT", "status": "TRADING", "isSpotTradingAllowed": true,
                "baseAsset": "BTC", "quoteAsset": "USDT"
            },
            {
                "symbol": "BREAKUSDT", "status": "BREAK", "isSpotTradingAllowed": true,
                "baseAsset": "BREAK", "quoteAsset": "USDT"
            },
            {
                "symbol": "BTCUSD", "status": "TRADING", "isSpotTradingAllowed": false,
                "baseAsset": "BTC", "quoteAsset": "USD"
            }
        ]
    })
    .to_string()
    .into_bytes()
}

fn usdm_exchange_info() -> Vec<u8> {
    json!({
        "symbols": [
            {
                "symbol": "BTCUSDT", "status": "TRADING", "contractType": "PERPETUAL",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USDT",
                "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "BTCUSDT_270326", "status": "TRADING", "contractType": "CURRENT_QUARTER",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USDT",
                "deliveryDate": DELIVERY_DATE_MS
            },
            {
                "symbol": "XAUUSDT", "status": "TRADING", "contractType": "PERPETUAL",
                "underlyingType": "TRADIFI", "baseAsset": "XAU", "quoteAsset": "USDT",
                "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "DEFIUSDT", "status": "TRADING", "contractType": "PERPETUAL",
                "underlyingType": "INDEX", "baseAsset": "DEFI", "quoteAsset": "USDT",
                "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "ETHUSDT", "status": "SETTLING", "contractType": "PERPETUAL",
                "underlyingType": "COIN", "baseAsset": "ETH", "quoteAsset": "USDT",
                "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "BTCUSDT_251226", "status": "TRADING", "contractType": "CURRENT_QUARTER",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USDT",
                "deliveryDate": EXPIRED_DELIVERY_MS
            }
        ]
    })
    .to_string()
    .into_bytes()
}

fn coinm_exchange_info() -> Vec<u8> {
    json!({
        "symbols": [
            {
                "symbol": "BTCUSD_PERP", "contractStatus": "TRADING", "contractType": "PERPETUAL",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USD",
                "contractSize": 100, "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "BTCUSD_270326", "contractStatus": "TRADING", "contractType": "NEXT_QUARTER",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USD",
                "contractSize": 100, "deliveryDate": DELIVERY_DATE_MS
            },
            {
                "symbol": "ETHUSD_PERP", "contractStatus": "TRADING", "contractType": "PERPETUAL",
                "underlyingType": "COIN", "baseAsset": "ETH", "quoteAsset": "USD",
                "contractSize": 10, "deliveryDate": 4133404800000i64
            },
            {
                "symbol": "BTCUSD_251226", "contractStatus": "TRADING", "contractType": "CURRENT_QUARTER",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USD",
                "contractSize": 100, "deliveryDate": EXPIRED_DELIVERY_MS
            },
            {
                "symbol": "BTCUSD_PERP", "contractStatus": "EXPIRED", "contractType": "PERPETUAL",
                "underlyingType": "COIN", "baseAsset": "BTC", "quoteAsset": "USD",
                "contractSize": 100, "deliveryDate": 4133404800000i64
            }
        ]
    })
    .to_string()
    .into_bytes()
}

fn ws_kline(
    symbol: &str,
    interval: &str,
    time: i64,
    volume: &str,
    base_volume: &str,
    closed: bool,
) -> String {
    json!({
        "e": "kline",
        "E": time + MINUTE - 1,
        "s": symbol,
        "k": {
            "t": time,
            "T": time + MINUTE - 1,
            "s": symbol,
            "i": interval,
            "o": "100", "c": "100.5", "h": "102", "l": "98.5",
            "v": volume,
            "n": 12,
            "x": closed,
            "q": base_volume
        }
    })
    .to_string()
}

#[test]
fn canonical_instrument_identity_is_distinct_across_markets_and_expiries() {
    let adapter = production_adapter();
    let spot = adapter
        .canonical_instrument("BTCUSDT", MarketType::Spot, None)
        .expect("spot");
    let usdm_perp = adapter
        .canonical_instrument("BTCUSDT", MarketType::Perpetual, None)
        .expect("usd-m perp");
    let usdm_dated = adapter
        .canonical_instrument("BTCUSDT_270326", MarketType::Future, Some(expiry()))
        .expect("usd-m dated");
    let coinm_perp = adapter
        .canonical_instrument("BTCUSD_PERP", MarketType::Perpetual, None)
        .expect("coin-m perp");
    let coinm_dated = adapter
        .canonical_instrument("BTCUSD_270326", MarketType::Future, Some(expiry()))
        .expect("coin-m dated");

    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    assert_eq!(spot.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(spot.contract_size(), None);
    assert_eq!(spot.display_name(), "BTC/USDT");
    assert_eq!(spot.description(), "BTC / USDT");

    assert_eq!(usdm_perp.market_type(), MarketType::Perpetual);
    assert_eq!(usdm_perp.expiry(), None);
    assert_eq!(usdm_perp.contract_style(), ContractStyle::Linear);
    assert_eq!(usdm_perp.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(usdm_perp.display_name(), "BTC/USDT");
    assert_eq!(usdm_perp.description(), "BTC / USDT Perpetual");

    assert_eq!(usdm_dated.market_type(), MarketType::Future);
    assert_eq!(usdm_dated.expiry(), Some(expiry()));
    assert_eq!(usdm_dated.contract_style(), ContractStyle::Linear);
    assert_eq!(usdm_dated.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(usdm_dated.description(), "BTC / USDT 2027-03-26 Future");

    assert_eq!(coinm_perp.market_type(), MarketType::Perpetual);
    assert_eq!(coinm_perp.contract_style(), ContractStyle::Inverse);
    assert_eq!(coinm_perp.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(coinm_perp.contract_size(), Some(100.0));
    assert_eq!(coinm_perp.quote(), "USD");
    assert_eq!(coinm_perp.description(), "BTC / USD Perpetual");

    assert_eq!(coinm_dated.market_type(), MarketType::Future);
    assert_eq!(coinm_dated.expiry(), Some(expiry()));
    assert_eq!(coinm_dated.contract_style(), ContractStyle::Inverse);
    assert_eq!(coinm_dated.contract_size(), Some(100.0));
    assert_eq!(coinm_dated.description(), "BTC / USD 2027-03-26 Future");

    // Spot and perpetual share a venue symbol but never a canonical series identity.
    let spot_key = spot.series_key(Timeframe::M1).expect("spot key");
    let perp_key = usdm_perp.series_key(Timeframe::M1).expect("perp key");
    assert_eq!(spot_key.symbol(), perp_key.symbol());
    assert_ne!(spot_key, perp_key);
    assert_ne!(spot_key.to_string(), perp_key.to_string());
    assert_eq!(spot_key.to_string(), "BINANCE:BTCUSDT");
    assert_eq!(perp_key.to_string(), "BINANCE:BTCUSDT:perp");
    assert_eq!(
        usdm_dated
            .series_key(Timeframe::M1)
            .expect("dated")
            .to_string(),
        "BINANCE:BTCUSDT_270326:future:2027-03-26"
    );
    assert_eq!(
        coinm_perp
            .series_key(Timeframe::M1)
            .expect("inverse")
            .to_string(),
        "BINANCE:BTCUSD_PERP:perp"
    );

    // Legacy spot keys and explicit keys keep their documented compatibility rules.
    adapter.validate_series(&spot_key).expect("spot valid");
    adapter.validate_series(&perp_key).expect("perp valid");
    adapter
        .validate_series(&usdm_dated.series_key(Timeframe::M1).expect("key"))
        .expect("usdm dated valid");
    adapter
        .validate_series(&coinm_perp.series_key(Timeframe::M1).expect("key"))
        .expect("coinm perp valid");
    adapter
        .validate_series(&coinm_dated.series_key(Timeframe::M1).expect("key"))
        .expect("coinm dated valid");
    assert!(
        adapter
            .canonical_instrument("BTCUSD_PERP", MarketType::Spot, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTCUSDT", MarketType::Future, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTCUSDT_270326", MarketType::Future, Some(past_expiry()))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTCUSDT_270326", MarketType::Perpetual, None)
            .is_none()
    );
    assert_eq!(
        adapter
            .canonical_symbol("btc/usd_perp")
            .expect("search perp")
            .market_type(),
        MarketType::Perpetual
    );
    assert_eq!(
        adapter
            .canonical_symbol("BTCUSDT_270326")
            .expect("search dated")
            .expiry(),
        Some(expiry())
    );
}

#[test]
fn expired_dated_futures_are_rejected_explicitly_on_live_and_history() {
    let adapter = production_adapter();
    let expired = SeriesKey::for_market(
        "BINANCE",
        MarketType::Future,
        "BTCUSDT_251226",
        Some(past_expiry()),
        Timeframe::M1,
    )
    .expect("expired key");
    let tick = SeriesKey::for_market(
        "BINANCE",
        MarketType::Future,
        "BTCUSDT_251226",
        Some(past_expiry()),
        Timeframe::Ticks(10),
    )
    .expect("expired tick key");
    for error in [
        adapter.validate_live_series(&expired).err(),
        adapter.history_request(&expired, 3, None).err(),
        adapter.parse_history(&expired, b"[]").err(),
        adapter.live_subscription(&expired).err(),
        adapter.handle_ws_message(&expired, "{}").err(),
        adapter.trade_subscription(&tick).err(),
        adapter.parse_ws_trades(&tick, "{}").err(),
        adapter.trade_history_request(&tick, 10, None).err(),
        adapter.parse_trade_history(&tick, b"[]").err(),
        adapter
            .fetch_history(&HttpClient::new(), &expired, 3, None, &CancelToken::new())
            .err(),
    ] {
        let error = error.expect("expired contract must fail explicitly");
        assert!(
            error.message().contains("expired"),
            "expected explicit expiry error, got: {}",
            error.message()
        );
    }
}

#[test]
fn discovery_filters_active_crypto_instruments_for_all_three_markets() {
    let (server, requests) = start_routing_server(vec![
        ("/api/v3/exchangeInfo", "200 OK", spot_exchange_info()),
        ("/fapi/v1/exchangeInfo", "200 OK", usdm_exchange_info()),
        ("/dapi/v1/exchangeInfo", "200 OK", coinm_exchange_info()),
    ]);
    let adapter = mock_adapter(&server);
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let spot = adapter
        .fetch_market_symbols(&client, "spot", &cancel)
        .expect("spot discovery");
    assert_eq!(spot.len(), 1);
    assert_eq!(spot[0].symbol(), "BTCUSDT");
    assert_eq!(spot[0].market_type(), MarketType::Spot);

    let usdm = adapter
        .fetch_market_symbols(&client, "usd-m", &cancel)
        .expect("usd-m discovery");
    let names: Vec<&str> = usdm.iter().map(CanonicalSymbol::symbol).collect();
    assert_eq!(names, vec!["BTCUSDT", "BTCUSDT_270326"]);
    assert_eq!(usdm[0].contract_style(), ContractStyle::Linear);
    assert_eq!(usdm[0].volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(usdm[0].contract_size(), None);
    assert_eq!(usdm[1].market_type(), MarketType::Future);
    assert_eq!(usdm[1].expiry(), Some(expiry()));
    assert_eq!(usdm[1].contract_style(), ContractStyle::Linear);

    let coinm = adapter
        .fetch_market_symbols(&client, "coin-m", &cancel)
        .expect("coin-m discovery");
    let names: Vec<&str> = coinm.iter().map(CanonicalSymbol::symbol).collect();
    assert_eq!(names, vec!["BTCUSD_270326", "BTCUSD_PERP", "ETHUSD_PERP"]);
    assert_eq!(coinm[0].market_type(), MarketType::Future);
    assert_eq!(coinm[0].expiry(), Some(expiry()));
    assert_eq!(coinm[0].contract_style(), ContractStyle::Inverse);
    assert_eq!(coinm[0].volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(coinm[0].contract_size(), Some(100.0));
    assert_eq!(coinm[2].contract_size(), Some(10.0));

    let combined = adapter
        .fetch_all_markets_symbols(&client, &cancel)
        .expect("combined");
    assert_eq!(combined.len(), 6);
    for symbol in &combined {
        let mapped = adapter
            .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
            .expect("round-trip identity");
        assert_eq!(mapped.market_type(), symbol.market_type());
        assert_eq!(mapped.expiry(), symbol.expiry());
        assert_eq!(mapped.base(), symbol.base());
        assert_eq!(mapped.quote(), symbol.quote());
        for timeframe in Timeframe::ALL {
            let series = symbol.series_key(timeframe).expect("series key");
            adapter.validate_series(&series).expect("valid series");
            adapter
                .history_request(&series, 1, None)
                .expect("history request");
        }
        adapter
            .live_subscription(&symbol.series_key(Timeframe::M1).expect("m1"))
            .expect("live subscription");
    }
    let paths: Vec<String> = requests
        .lock()
        .expect("requests")
        .iter()
        .map(|request| request.path().to_owned())
        .collect();
    assert_eq!(paths.len(), 6);
    assert_eq!(
        paths,
        vec![
            "/api/v3/exchangeInfo",
            "/fapi/v1/exchangeInfo",
            "/dapi/v1/exchangeInfo",
            "/api/v3/exchangeInfo",
            "/fapi/v1/exchangeInfo",
            "/dapi/v1/exchangeInfo",
        ]
    );
    assert!(adapter.market_symbols_request("unknown").is_err());
    assert!(adapter.parse_market_symbols("unknown", b"{}").is_err());
    assert!(adapter.market_server_time_request("unknown").is_err());
    assert!(
        adapter
            .fetch_market_symbols(&client, "unknown", &cancel)
            .is_err()
    );
}

#[test]
fn history_and_server_time_route_by_market_and_use_base_asset_volume() {
    let (server, requests) = start_routing_server(vec![
        (
            "/api/v3/klines",
            "200 OK",
            klines_body("11.981", Some("584613.87830")),
        ),
        (
            "/fapi/v1/klines",
            "200 OK",
            klines_body("11.981", Some("584613.87830")),
        ),
        // COIN-M field 5 = 982 contracts; field 7 = 2.01447395 BTC base asset volume.
        (
            "/dapi/v1/klines",
            "200 OK",
            klines_body("982", Some("2.01447395")),
        ),
        (
            "/api/v3/time",
            "200 OK",
            br#"{"serverTime":1798272642896}"#.to_vec(),
        ),
        (
            "/fapi/v1/time",
            "200 OK",
            br#"{"serverTime":1798272645123}"#.to_vec(),
        ),
        (
            "/dapi/v1/time",
            "200 OK",
            br#"{"serverTime":1798272647456}"#.to_vec(),
        ),
    ]);
    let adapter = mock_adapter(&server);
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    for (series, expected_path, expected_query, expected_volume) in [
        (spot_key(), "/api/v3/klines", "symbol=BTCUSDT", 11.981),
        (perpetual_key(), "/fapi/v1/klines", "symbol=BTCUSDT", 11.981),
        (
            usdm_dated_key(),
            "/fapi/v1/klines",
            "symbol=BTCUSDT_270326",
            11.981,
        ),
        (
            coinm_perp_key(),
            "/dapi/v1/klines",
            "symbol=BTCUSD_PERP",
            2.01447395,
        ),
        (
            coinm_dated_key(),
            "/dapi/v1/klines",
            "symbol=BTCUSD_270326",
            2.01447395,
        ),
    ] {
        let request = adapter
            .history_request(&series, 3, Some(T0 + 10 * MINUTE))
            .expect("history request");
        assert!(request.url().to_string().contains(expected_query));
        let updates = adapter
            .parse_history(
                &series,
                klines_body(
                    if expected_path == "/dapi/v1/klines" {
                        "982"
                    } else {
                        "11.981"
                    },
                    Some(if expected_path == "/dapi/v1/klines" {
                        "2.01447395"
                    } else {
                        "584613.87830"
                    }),
                )
                .as_slice(),
            )
            .expect("parse history");
        assert_eq!(updates.len(), 3);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(key, bar) => {
                    assert_eq!(key, &series);
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.volume(), expected_volume);
                }
                other => panic!("expected closed bar, got {other:?}"),
            }
        }
    }
    // Real HTTP fetch exercises the routing, request and parser together.
    let updates = adapter
        .fetch_history(
            &client,
            &coinm_perp_key(),
            3,
            Some(T0 + 10 * MINUTE),
            &cancel,
        )
        .expect("coin-m fetch");
    assert_eq!(updates.len(), 3);
    assert!(
        matches!(&updates[0], BarUpdate::Closed(_, bar) if (bar.volume() - 2.01447395).abs() < 1e-12)
    );

    for (market, expected_ms, expected_path) in [
        ("spot", 1_798_272_642_896, "/api/v3/time"),
        ("usd-m", 1_798_272_645_123, "/fapi/v1/time"),
        ("coin-m", 1_798_272_647_456, "/dapi/v1/time"),
    ] {
        assert_eq!(
            adapter
                .fetch_market_server_time(&client, market, &cancel)
                .expect("server time"),
            expected_ms
        );
        assert_eq!(
            adapter
                .market_server_time_request(market)
                .expect("request")
                .url()
                .to_string(),
            server.url("http", expected_path)
        );
    }
    assert_eq!(
        adapter
            .fetch_server_time(&client, &cancel)
            .expect("spot server time"),
        1_798_272_642_896
    );
    let paths: Vec<String> = requests
        .lock()
        .expect("requests")
        .iter()
        .map(|request| request.path().to_owned())
        .collect();
    assert_eq!(
        paths,
        vec![
            "/dapi/v1/klines",
            "/api/v3/time",
            "/fapi/v1/time",
            "/dapi/v1/time",
            "/api/v3/time"
        ]
    );
}

#[test]
fn ws_subscriptions_and_kline_handlers_route_per_market() {
    let (server, _requests) = start_routing_server(vec![]);
    let adapter = mock_adapter(&server);
    for (series, expected_stream) in [
        (spot_key(), "/ws/btcusdt@kline_1m"),
        (perpetual_key(), "/market/ws/btcusdt@kline_1m"),
        (usdm_dated_key(), "/market/ws/btcusdt_270326@kline_1m"),
        (coinm_perp_key(), "/ws/btcusd_perp@kline_1m"),
        (coinm_dated_key(), "/ws/btcusd_270326@kline_1m"),
    ] {
        let sub = adapter.live_subscription(&series).expect("subscription");
        assert_eq!(sub.ws_url.path, expected_stream);
        assert!(sub.subscribe_messages.is_empty());
    }
    let weekly = SeriesKey::for_market(
        "BINANCE",
        MarketType::Perpetual,
        "BTCUSDT",
        None,
        Timeframe::W1,
    )
    .expect("weekly perp");
    assert_eq!(
        adapter
            .live_subscription(&weekly)
            .expect("weekly sub")
            .ws_url
            .path,
        "/market/ws/btcusdt@kline_1d"
    );
    assert!(
        BinanceAdapter::with_market_endpoints(
            "ftp://x", "ws://x", "http://y", "ws://y", "http://z", "ws://z"
        )
        .is_err()
    );

    // Spot and USDⓈ-M use k.v; COIN-M uses k.q for base asset volume, ignoring contract k.v.
    for (series, symbol, contract_volume, base_volume, expected_volume) in [
        (spot_key(), "BTCUSDT", "11.981", "584613.87830", 11.981),
        (perpetual_key(), "BTCUSDT", "11.981", "584613.87830", 11.981),
        (
            coinm_perp_key(),
            "BTCUSD_PERP",
            "982",
            "2.01447395",
            2.01447395,
        ),
    ] {
        let frame = ws_kline(symbol, "1m", T0, contract_volume, base_volume, false);
        let updates = adapter
            .handle_ws_message(&series, &frame)
            .expect("ws forming");
        assert_eq!(updates.len(), 1);
        match &updates[0] {
            BarUpdate::Forming(key, bar) => {
                assert_eq!(key, &series);
                assert_eq!(bar.time(), T0);
                assert!(
                    (bar.volume() - expected_volume).abs() < 1e-12,
                    "{symbol} volume"
                );
            }
            other => panic!("expected forming update, got {other:?}"),
        }
        let closed = ws_kline(symbol, "1m", T0, contract_volume, base_volume, true);
        assert!(
            matches!(&adapter.handle_ws_message(&series, &closed).expect("closed")[0],
            BarUpdate::Closed(key, bar) if key == &series && (bar.volume() - expected_volume).abs() < 1e-12)
        );
        let wrong_symbol = ws_kline("ETHUSDT", "1m", T0, contract_volume, base_volume, false);
        assert!(
            adapter
                .handle_ws_message(&series, &wrong_symbol)
                .expect("unrelated")
                .is_empty()
        );
        let wrong_interval = ws_kline(symbol, "5m", T0, contract_volume, base_volume, false);
        assert!(
            adapter
                .handle_ws_message(&series, &wrong_interval)
                .expect("unrelated")
                .is_empty()
        );
    }
    // COIN-M WS kline without base-asset `q` is rejected instead of treating contracts as BTC.
    let missing_q = json!({
        "e": "kline", "s": "BTCUSD_PERP",
        "k": {"t": T0, "i": "1m", "o": "100", "c": "100.5", "h": "102", "l": "98.5", "v": "982", "x": false}
    }).to_string();
    assert!(
        adapter
            .handle_ws_message(&coinm_perp_key(), &missing_q)
            .is_err()
    );
    assert!(
        adapter
            .handle_ws_message(&spot_key(), r#"{"e":"error","m":"bad"}"#)
            .is_err()
    );
}

#[test]
fn trade_feeds_use_spot_trade_and_futures_aggtrade_with_honest_units() {
    let (server, requests) = start_routing_server(vec![
        (
            "/api/v3/aggTrades",
            "200 OK",
            json!([
                {"a": 1, "p": "100.5", "q": "0.012", "T": T0 + 1000, "m": true}
            ])
            .to_string()
            .into_bytes(),
        ),
        (
            "/fapi/v1/aggTrades",
            "200 OK",
            json!([
                {"a": 2, "p": "100.5", "q": "0.25", "T": T0 + 1000, "m": false}
            ])
            .to_string()
            .into_bytes(),
        ),
        (
            "/dapi/v1/aggTrades",
            "200 OK",
            json!([
                {"a": 3, "p": "50000", "q": "2", "T": T0 + 1000, "m": true}
            ])
            .to_string()
            .into_bytes(),
        ),
    ]);
    let adapter = mock_adapter(&server);
    let tick = |key: &SeriesKey| {
        SeriesKey::for_market(
            key.venue(),
            key.market_type(),
            key.symbol(),
            key.expiry(),
            Timeframe::Ticks(10),
        )
        .expect("tick key")
    };

    for (key, expected_path) in [
        (spot_key(), "/ws/btcusdt@trade"),
        (perpetual_key(), "/market/ws/btcusdt@aggTrade"),
        (coinm_perp_key(), "/ws/btcusd_perp@aggTrade"),
        (usdm_dated_key(), "/market/ws/btcusdt_270326@aggTrade"),
        (coinm_dated_key(), "/ws/btcusd_270326@aggTrade"),
    ] {
        let sub = adapter.trade_subscription(&tick(&key)).expect("trade sub");
        assert_eq!(sub.ws_url.path, expected_path);
    }

    let spot_trade =
        json!({"e":"trade","t":42,"s":"BTCUSDT","p":"100.5","q":"0.012","T":T0+1000,"m":true})
            .to_string();
    let trades = adapter
        .parse_ws_trades(&tick(&spot_key()), &spot_trade)
        .expect("spot trade");
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].id(), Some("t:42"));
    assert_eq!(trades[0].side(), Some(TradeSide::Sell));
    assert_eq!(trades[0].quantity(), 0.012);

    let agg =
        json!({"e":"aggTrade","a":99,"s":"BTCUSDT","p":"100.5","q":"0.25","T":T0+1000,"m":false})
            .to_string();
    let trades = adapter
        .parse_ws_trades(&tick(&perpetual_key()), &agg)
        .expect("usdm aggTrade");
    assert_eq!(trades[0].id(), Some("a:99"));
    assert_eq!(trades[0].side(), Some(TradeSide::Buy));
    assert_eq!(trades[0].quantity(), 0.25);
    // Spot subscription ignores futures aggTrade frames and vice versa.
    assert!(
        adapter
            .parse_ws_trades(&tick(&spot_key()), &agg)
            .expect("wrong event")
            .is_empty()
    );
    assert!(
        adapter
            .parse_ws_trades(&tick(&perpetual_key()), &spot_trade)
            .expect("wrong event")
            .is_empty()
    );

    // COIN-M q=2 contracts x 100 USD / 50000 USD = 0.004 BTC base quantity.
    let inverse_agg = json!({"e":"aggTrade","a":7,"s":"BTCUSD_PERP","p":"50000","q":"2","T":T0+1000,"m":true,"st":2}).to_string();
    let trades = adapter
        .parse_ws_trades(&tick(&coinm_perp_key()), &inverse_agg)
        .expect("coin-m aggTrade");
    assert_eq!(trades[0].quantity(), 0.004);
    assert_eq!(trades[0].id(), Some("a:7"));

    for (key, expected_path, expected_qty) in [
        (spot_key(), "/api/v3/aggTrades", 0.012),
        (perpetual_key(), "/fapi/v1/aggTrades", 0.25),
        (coinm_perp_key(), "/dapi/v1/aggTrades", 0.004),
    ] {
        let tick_series = tick(&key);
        let request = adapter
            .trade_history_request(&tick_series, 10, Some(T0 + 2000))
            .expect("request");
        assert!(request.url().to_string().contains("&endTime="));
        let body = if expected_path == "/dapi/v1/aggTrades" {
            json!([{"a": 3, "p": "50000", "q": "2", "T": T0 + 1000, "m": true}])
                .to_string()
                .into_bytes()
        } else if expected_path == "/fapi/v1/aggTrades" {
            json!([{"a": 2, "p": "100.5", "q": "0.25", "T": T0 + 1000, "m": false}])
                .to_string()
                .into_bytes()
        } else {
            json!([{"a": 1, "p": "100.5", "q": "0.012", "T": T0 + 1000, "m": true}])
                .to_string()
                .into_bytes()
        };
        let trades = adapter
            .parse_trade_history(&tick_series, &body)
            .expect("parse history");
        assert_eq!(trades.len(), 1);
        assert!((trades[0].quantity() - expected_qty).abs() < 1e-12);
    }
    let history = adapter
        .fetch_trade_history(
            &HttpClient::new(),
            &tick(&coinm_perp_key()),
            10,
            None,
            &CancelToken::new(),
        )
        .expect("fetch coin-m trades");
    assert_eq!(history.len(), 1);
    assert!((history[0].quantity() - 0.004).abs() < 1e-12);
    let paths: Vec<String> = requests
        .lock()
        .expect("requests")
        .iter()
        .map(|r| r.path().to_owned())
        .collect();
    assert_eq!(paths, vec!["/dapi/v1/aggTrades"]);
}

#[test]
fn live_ws_handshake_uses_routed_usdm_path_and_parses_frame() {
    let frame = ws_kline("BTCUSDT", "1m", T0, "11.981", "584613.87830", false);
    let (server, record) = start_ws_server(0, vec![frame]);
    let adapter = BinanceAdapter::with_market_endpoints(
        &server.url("http", ""),
        &server.url("ws", ""),
        &server.url("http", ""),
        &server.url("ws", ""),
        &server.url("http", ""),
        &server.url("ws", ""),
    )
    .expect("adapter");
    let series = perpetual_key();
    let sub = adapter.live_subscription(&series).expect("subscription");
    let cancel = CancelToken::new();
    let mut socket = sub.open(5_000, &cancel).expect("connect");
    let message = socket.read_message().expect("read frame");
    let _ = socket.close();
    let WsMessage::Text(text) = message else {
        panic!("expected text frame");
    };
    let updates = adapter.handle_ws_message(&series, &text).expect("parse");
    assert_eq!(updates.len(), 1);
    assert!(
        matches!(&updates[0], BarUpdate::Forming(key, bar) if key == &series && (bar.volume() - 11.981).abs() < 1e-12)
    );
    assert_eq!(
        record.lock().expect("record").path,
        "/market/ws/btcusdt@kline_1m"
    );
}

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() == Some("1")
}

/// Opt-in live check across all five market/symbol combinations. Never prints prices or
/// payloads and never writes venue data to the repository.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_binance_markets() {
    if !live_enabled() {
        println!("SKIP live_smoke_binance_markets: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = BinanceAdapter::new().expect("production adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let local_now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms fits i64");

    // Verify live discovery filters out TRADIFI, non-TRADING and expired contracts.
    for market in ["spot", "usd-m", "coin-m"] {
        let symbols = adapter
            .fetch_market_symbols(&client, market, &cancel)
            .unwrap_or_else(|error| panic!("{market}: discovery failed: {error}"));
        assert!(!symbols.is_empty(), "{market}: empty discovery");
        for symbol in &symbols {
            assert_eq!(symbol.venue(), "BINANCE");
            assert_eq!(symbol.volume_unit(), VolumeUnit::BaseAsset);
            if let Some(exp) = symbol.expiry() {
                assert!(
                    !exp.is_expired_at(local_now),
                    "{market}: listed expired {}",
                    symbol.symbol()
                );
            }
        }
        println!("BINANCE DISCOVERY OK {market}: listed={}", symbols.len());
    }

    let cases: [(&str, &str, SeriesKey, SeriesKey, bool); 5] = [
        ("spot", "spot", spot_key(), tick_for(&spot_key()), true),
        (
            "usd-m-perp",
            "usd-m",
            perpetual_key(),
            tick_for(&perpetual_key()),
            true,
        ),
        (
            "usd-m-dated",
            "usd-m",
            usdm_dated_key(),
            tick_for(&usdm_dated_key()),
            false,
        ),
        (
            "coin-m-perp",
            "coin-m",
            coinm_perp_key(),
            tick_for(&coinm_perp_key()),
            true,
        ),
        (
            "coin-m-dated",
            "coin-m",
            coinm_dated_key(),
            tick_for(&coinm_dated_key()),
            false,
        ),
    ];
    for (label, market, series, tick_series, expect_liquid) in cases {
        let started = Instant::now();
        let updates = adapter
            .fetch_history(&client, &series, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{label}: REST history failed: {error}"));
        let closed = updates.iter().filter(|update| !update.is_forming()).count();
        let forming = updates.iter().filter(|update| update.is_forming()).count();
        assert!(closed > 0 && closed <= 3, "{label}: closed={closed}");
        for update in &updates {
            assert_eq!(update.series(), &series, "{label}: series identity");
            match update {
                BarUpdate::Closed(_, bar) => {
                    assert_eq!(Timeframe::M1.bucket_start(bar.time()), Some(bar.time()));
                }
                BarUpdate::Forming(_, bar) => {
                    assert_eq!(Timeframe::M1.bucket_start(bar.time()), Some(bar.time()));
                }
            }
        }
        let server_time = adapter
            .fetch_market_server_time(&client, market, &cancel)
            .unwrap_or_else(|error| panic!("{label}: server time failed: {error}"));
        assert!(
            (server_time - local_now).abs() < 120_000,
            "{label}: implausible server clock"
        );

        let trade_history = adapter
            .fetch_trade_history(&client, &tick_series, 10, None, &cancel)
            .unwrap_or_else(|error| panic!("{label}: aggTrades failed: {error}"));
        if expect_liquid {
            assert!(!trade_history.is_empty(), "{label}: empty aggTrades");
        }

        let candle_sub = adapter.live_subscription(&series).expect("ws subscription");
        let cancel_ws = CancelToken::new();
        let cancel_thread = cancel_ws.clone();
        let guard = std::thread::spawn(move || {
            for _ in 0..200 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = candle_sub
            .open(12_000, &cancel_ws)
            .unwrap_or_else(|error| panic!("{label}: WS connect failed: {error}"));
        let mut ws_messages = 0usize;
        let mut ws_updates = 0usize;
        let mut last_issue: Option<String> = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        while ws_messages < 20 && ws_updates == 0 && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(WsMessage::Text(text))) => {
                    ws_messages += 1;
                    match adapter.handle_ws_message(&series, &text) {
                        Ok(list) => {
                            for update in &list {
                                assert_eq!(update.series(), &series, "{label}: WS series mismatch");
                            }
                            ws_updates += list.len();
                        }
                        Err(error) => last_issue = Some(error.message().to_owned()),
                    }
                }
                Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) => {}
                Ok(Some(WsMessage::Close { .. })) | Ok(None) => {}
                Err(error) => {
                    last_issue = Some(error.to_string());
                    break;
                }
            }
        }
        cancel_ws.cancel();
        let _ = socket.close();
        let _ = guard.join();
        // Binance only pushes kline WS frames when a trade occurs; illiquid dated
        // contracts can stay silent for the whole window. The subscription itself
        // opened successfully above, so report updates honestly without requiring
        // live prints on those contracts.
        if expect_liquid {
            assert!(
                ws_updates > 0,
                "{label}: no WS candle updates (last issue: {last_issue:?})"
            );
        }

        let trade_sub = adapter
            .trade_subscription(&tick_series)
            .expect("trade subscription");
        let cancel_trades = CancelToken::new();
        let cancel_trade_thread = cancel_trades.clone();
        let trade_guard = std::thread::spawn(move || {
            for _ in 0..120 {
                if cancel_trade_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_trade_thread.cancel();
        });
        let mut trade_socket = trade_sub
            .open(12_000, &cancel_trades)
            .unwrap_or_else(|error| panic!("{label}: trade WS connect failed: {error}"));
        let mut trade_messages = 0usize;
        let mut live_trades = 0usize;
        let trade_deadline =
            Instant::now() + Duration::from_secs(if expect_liquid { 10 } else { 3 });
        while trade_messages < 20 && live_trades == 0 && Instant::now() < trade_deadline {
            let remaining = trade_deadline.saturating_duration_since(Instant::now());
            match trade_socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(WsMessage::Text(text))) => {
                    trade_messages += 1;
                    if let Ok(trades) = adapter.parse_ws_trades(&tick_series, &text) {
                        live_trades += trades.len();
                    }
                }
                Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)))
                | Ok(Some(WsMessage::Close { .. }))
                | Ok(None) => {}
                Err(_) => break,
            }
        }
        cancel_trades.cancel();
        let _ = trade_socket.close();
        let _ = trade_guard.join();
        if expect_liquid {
            assert!(
                live_trades > 0,
                "{label}: no live trades after {trade_messages} messages"
            );
        }
        println!(
            "LIVE BINANCE MARKET OK {label} ({market}): rest_closed={closed} rest_forming={forming} aggtrades={} ws_messages={ws_messages} ws_updates={ws_updates} trade_messages={trade_messages} live_trades={live_trades} elapsed_ms={}",
            trade_history.len(),
            started.elapsed().as_millis()
        );
    }
}

fn tick_for(key: &SeriesKey) -> SeriesKey {
    SeriesKey::for_market(
        key.venue(),
        key.market_type(),
        key.symbol(),
        key.expiry(),
        Timeframe::Ticks(10),
    )
    .expect("tick series")
}
