//! Deterministic multi-market Deribit adapter tests plus an opt-in live smoke test.
//!
//! Spot, inverse/linear perpetuals and dated futures are driven against synthetic
//! provider-shaped payloads on ephemeral loopback servers. No real venue data is committed.
//!
//! Opt-in live check (must never be run in CI gates):
//!   $env:OCHART_LIVE_SMOKE="1"
//!   cargo test -p ochart-adapters --test deribit_markets -- --ignored --nocapture

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{TestRequest, TestServer, read_http_request, respond, start_ws_server};
use ochart_adapters::{
    CanonicalSymbol, ContractStyle, DeribitAdapter, Expiry, MarketType, VenueAdapter, VolumeUnit,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe, TradeSide};
use ochart_net::{CancelToken, HttpClient, WsMessage};
use serde_json::{Value, json};

const T0: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const FUTURE_EXPIRY: &str = "2027-01-01";
const FUTURE_TIMESTAMP: i64 = 1_798_790_400_000; // 2027-01-01T08:00:00Z
const PAST_EXPIRY: &str = "2026-12-25";
fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_millis(),
    )
    .expect("ms fits i64")
}

fn expiry() -> Expiry {
    Expiry::parse(FUTURE_EXPIRY).expect("future expiry")
}

fn past_expiry() -> Expiry {
    Expiry::parse(PAST_EXPIRY).expect("past expiry")
}

fn canonical(input: &str, market_type: MarketType, expiry: Option<Expiry>) -> CanonicalSymbol {
    production_adapter()
        .canonical_instrument(input, market_type, expiry)
        .unwrap_or_else(|| panic!("canonical instrument {input} {market_type} {expiry:?}"))
}

fn spot_key() -> SeriesKey {
    canonical("BTC_USDT", MarketType::Spot, None)
        .series_key(Timeframe::M1)
        .expect("spot series")
}

fn inverse_perp_key() -> SeriesKey {
    canonical("BTC-PERPETUAL", MarketType::Perpetual, None)
        .series_key(Timeframe::M1)
        .expect("inverse perp series")
}

fn linear_perp_key() -> SeriesKey {
    canonical("SOL_USDC-PERPETUAL", MarketType::Perpetual, None)
        .series_key(Timeframe::M1)
        .expect("linear perp series")
}

fn dated_future_key() -> SeriesKey {
    canonical("BTC-1JAN27", MarketType::Future, Some(expiry()))
        .series_key(Timeframe::M1)
        .expect("dated future series")
}

fn production_adapter() -> DeribitAdapter {
    DeribitAdapter::new().expect("production deribit adapter")
}

fn mock_adapter(server: &TestServer) -> DeribitAdapter {
    DeribitAdapter::with_endpoints(&server.url("http", ""), &server.url("ws", "/api/v2"))
        .expect("mock endpoints")
}

fn start_routing_server<F>(handler: F) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>)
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

fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

fn rpc(result: Value) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": 1, "result": result})
        .to_string()
        .into_bytes()
}

fn instruments_payload() -> Vec<u8> {
    rpc(json!([
        {
            "instrument_name": "BTC_USDT", "kind": "spot", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USDT", "instrument_type": "linear",
            "contract_size": 0.0001, "is_cbe_routed": false
        },
        {
            "instrument_name": "BTC_USDC", "kind": "spot", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USDC", "instrument_type": "linear",
            "contract_size": 1e-8, "is_cbe_routed": true
        },
        {
            "instrument_name": "BTC-PERPETUAL", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USD", "instrument_type": "reversed",
            "contract_size": 10.0, "settlement_period": "perpetual",
            "expiration_timestamp": 32503708800000i64
        },
        {
            "instrument_name": "SOL_USDC-PERPETUAL", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "SOL", "quote_currency": "USDC", "instrument_type": "linear",
            "contract_size": 0.1, "settlement_period": "perpetual",
            "expiration_timestamp": 32503708800000i64
        },
        {
            "instrument_name": "BTC-1JAN27", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USD", "instrument_type": "reversed",
            "contract_size": 10.0, "settlement_period": "week",
            "expiration_timestamp": FUTURE_TIMESTAMP
        },
        {
            "instrument_name": "BTC_USDC-26MAR27", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USDC", "instrument_type": "linear",
            "contract_size": 0.01, "settlement_period": "month",
            "expiration_timestamp": 1_806_048_000_000i64
        },
        {
            "instrument_name": "BTC-1JAN27-100000-C", "kind": "option", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USD", "contract_size": 1.0
        },
        {
            "instrument_name": "BTC-1JAN27-C", "kind": "option_combo", "state": "open", "is_active": true
        },
        {
            "instrument_name": "BTC-25DEC26", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USD", "instrument_type": "reversed",
            "expiration_timestamp": 1_798_665_600_000i64
        },
        {
            "instrument_name": "BTC-1JAN27", "kind": "future", "state": "open", "is_active": true,
            "base_currency": "BTC", "quote_currency": "USD", "instrument_type": "reversed",
            "expiration_timestamp": 1_798_665_600_000i64
        },
        {
            "instrument_name": "ETH-PERPETUAL", "kind": "future", "state": "closed", "is_active": true
        },
        {
            "instrument_name": "XRP-PERPETUAL", "kind": "future", "state": "open", "is_active": false
        },
        {
            "instrument_name": "BAD NAME", "kind": "future", "state": "open", "is_active": true
        }
    ]))
}

fn chart_body(start: i64, count: i64) -> Vec<u8> {
    let ticks: Vec<i64> = (0..count).map(|index| start + index * MINUTE).collect();
    let open: Vec<f64> = (0..count).map(|index| 100.0 + index as f64).collect();
    let high: Vec<f64> = open.iter().map(|price| price + 2.0).collect();
    let low: Vec<f64> = open.iter().map(|price| price - 1.0).collect();
    let close: Vec<f64> = open.iter().map(|price| price + 0.5).collect();
    let volume: Vec<f64> = (0..count).map(|index| 1.25 + index as f64).collect();
    rpc(json!({
        "ticks": ticks, "open": open, "high": high, "low": low,
        "close": close, "volume": volume, "cost": vec![0.0; count as usize], "status": "ok"
    }))
}

fn ws_candle_frame(instrument: &str, tick: i64, close: f64, volume: f64) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "subscription",
        "params": {
            "channel": format!("chart.trades.{instrument}.1"),
            "data": {
                "open": close - 1.0, "high": close + 1.0, "low": close - 2.0,
                "close": close, "volume": volume, "cost": volume * close, "tick": tick
            }
        }
    })
    .to_string()
}

fn ws_trade_frame(instrument: &str, time: i64) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "subscription",
        "params": {
            "channel": format!("trades.{instrument}.100ms"),
            "data": [{
                "trade_id": format!("{instrument}-1"), "timestamp": time,
                "price": 100.0, "amount": 0.5, "direction": "buy"
            }]
        }
    })
    .to_string()
}

fn trade_history_body(instrument: &str) -> Vec<u8> {
    rpc(json!({
        "trades": [{
            "trade_id": format!("{instrument}-2"), "instrument_name": instrument,
            "timestamp": T0 + 1_000, "price": 101.0, "amount": 0.25, "direction": "sell"
        }],
        "has_more": false
    }))
}

fn assert_discovery_contract(adapter: &dyn VenueAdapter, symbols: &[CanonicalSymbol]) {
    let mut previous: Option<&str> = None;
    for symbol in symbols {
        assert_eq!(symbol.venue(), "DERIBIT");
        if let Some(previous) = previous {
            assert!(
                previous < symbol.symbol(),
                "unsorted/deduped: {previous} -> {}",
                symbol.symbol()
            );
        }
        previous = Some(symbol.symbol());
        let mapped = adapter
            .canonical_symbol(symbol.symbol())
            .expect("round-trip");
        assert!(symbol.matches_canonical_identity(&mapped));
        assert_eq!(symbol.volume_unit(), VolumeUnit::BaseAsset);
        for timeframe in Timeframe::ALL {
            let series = symbol
                .series_key(timeframe)
                .expect("full identity series key");
            adapter.validate_series(&series).unwrap_or_else(|error| {
                panic!("{} {} invalid: {error}", symbol.symbol(), timeframe.code())
            });
            if adapter.descriptor().interval(timeframe).is_some() {
                let request = adapter
                    .history_request(&series, 1, None)
                    .unwrap_or_else(|error| panic!("{} history request: {error}", symbol.symbol()));
                assert!(request.url().to_string().contains(symbol.venue_symbol()));
            }
        }
        let subscription = adapter
            .live_subscription(&symbol.series_key(Timeframe::M1).expect("m1"))
            .expect("live subscription");
        assert!(subscription.subscribe_messages[0].contains(symbol.venue_symbol()));
    }
}

#[test]
fn canonical_instrument_enforces_full_identity() {
    let adapter = production_adapter();
    let spot = adapter
        .canonical_instrument("BTC_USDT", MarketType::Spot, None)
        .expect("spot");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.expiry(), None);
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    assert_eq!(spot.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(spot.contract_size(), None);
    assert_eq!(spot.base(), "BTC");
    assert_eq!(spot.quote(), "USDT");
    assert_eq!(spot.display_name(), "BTC/USDT");
    assert_eq!(spot.description(), "BTC / USDT");
    assert_eq!(spot.label(), "DERIBIT:BTC_USDT");

    let inverse = adapter
        .canonical_instrument("BTC-PERPETUAL", MarketType::Perpetual, None)
        .expect("inverse perp");
    assert_eq!(inverse.market_type(), MarketType::Perpetual);
    assert_eq!(inverse.expiry(), None);
    assert_eq!(inverse.contract_style(), ContractStyle::Inverse);
    assert_eq!(inverse.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(inverse.description(), "BTC Perpetual");
    assert_eq!(inverse.label(), "DERIBIT:BTC-PERPETUAL:perp");

    let linear = adapter
        .canonical_instrument("SOL_USDC-PERPETUAL", MarketType::Perpetual, None)
        .expect("linear perp");
    assert_eq!(linear.market_type(), MarketType::Perpetual);
    assert_eq!(linear.contract_style(), ContractStyle::Linear);
    assert_eq!(linear.base(), "SOL");
    assert_eq!(linear.quote(), "USDC");
    assert_eq!(linear.volume_unit(), VolumeUnit::BaseAsset);

    let dated = adapter
        .canonical_instrument("BTC-1JAN27", MarketType::Future, Some(expiry()))
        .expect("dated future");
    assert_eq!(dated.market_type(), MarketType::Future);
    assert_eq!(dated.expiry(), Some(expiry()));
    assert_eq!(dated.contract_style(), ContractStyle::Inverse);
    assert_eq!(dated.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(dated.description(), "BTC 1JAN27 Future");
    assert_eq!(dated.label(), "DERIBIT:BTC-1JAN27:future:2027-01-01");

    let linear_dated = adapter
        .canonical_instrument(
            "BTC_USDC-26MAR27",
            MarketType::Future,
            Some(Expiry::parse("2027-03-26").expect("expiry")),
        )
        .expect("linear dated future");
    assert_eq!(linear_dated.contract_style(), ContractStyle::Linear);
    assert_eq!(linear_dated.quote(), "USDC");

    // Explicit identities must never cross market types, expiries or option names.
    assert!(
        adapter
            .canonical_instrument("BTC_USDT", MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC_USDT", MarketType::Future, Some(expiry()))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC-PERPETUAL", MarketType::Future, Some(expiry()))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC-1JAN27", MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC-1JAN27", MarketType::Future, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC-1JAN27", MarketType::Future, Some(past_expiry()))
            .is_none()
    );
    for option in [
        "BTC-1JAN27-100000-C",
        "BTC-27MAR26-100000-C",
        "AVAX_USDC-31DEC26-4d8-C",
        "BTC-1JAN27-C",
    ] {
        assert!(
            adapter.canonical_symbol(option).is_none(),
            "option {option}"
        );
        assert!(
            adapter
                .canonical_instrument(option, MarketType::Future, Some(expiry()))
                .is_none()
        );
    }
    assert!(adapter.canonical_symbol("BTC").is_none());
    assert!(adapter.canonical_symbol("BTC-1JAN27-100000-C").is_none());

    // Full-identity SeriesKeys differ across spot, perp and dated future.
    let spot_m1 = spot.series_key(Timeframe::M1).expect("spot key");
    let inverse_m1 = inverse.series_key(Timeframe::M1).expect("inverse key");
    let dated_m1 = dated.series_key(Timeframe::M1).expect("dated key");
    assert_ne!(spot_m1, inverse_m1);
    assert_ne!(inverse_m1, dated_m1);
    assert_eq!(inverse_m1.market_type(), MarketType::Perpetual);
    assert_eq!(dated_m1.expiry(), Some(expiry()));
    // Legacy SeriesKey::new compatibility for the offline default perpetuals.
    let legacy = SeriesKey::new("DERIBIT", "BTC-PERPETUAL", Timeframe::M1).expect("legacy");
    assert!(!legacy.has_explicit_market());
    adapter.validate_series(&legacy).expect("legacy validation");
}

#[test]
fn discovery_includes_spot_perps_and_dated_futures_without_options_or_expired() {
    let (server, requests) = start_routing_server(|request| match request.path() {
        "/api/v2/public/get_instruments" => ("200 OK".to_owned(), instruments_payload()),
        _ => (
            "404 Not Found".to_owned(),
            br#"{"error":{"code":-32601,"message":"not found"}}"#.to_vec(),
        ),
    });
    let adapter = mock_adapter(&server);
    let symbols = adapter
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("fetch symbols");
    let listed: Vec<&str> = symbols.iter().map(CanonicalSymbol::symbol).collect();
    assert_eq!(
        listed,
        vec![
            "BTC-1JAN27",
            "BTC-PERPETUAL",
            "BTC_USDC-26MAR27",
            "BTC_USDT",
            "SOL_USDC-PERPETUAL",
        ]
    );
    assert_discovery_contract(&adapter, &symbols);
    let find = |name: &str| {
        symbols
            .iter()
            .find(|symbol| symbol.symbol() == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let spot = find("BTC_USDT");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.expiry(), None);
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    assert_eq!(spot.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(spot.contract_size(), Some(0.0001));

    let inverse = find("BTC-PERPETUAL");
    assert_eq!(inverse.market_type(), MarketType::Perpetual);
    assert_eq!(inverse.expiry(), None);
    assert_eq!(inverse.contract_style(), ContractStyle::Inverse);
    assert_eq!(inverse.contract_size(), Some(10.0));
    assert_eq!(inverse.volume_unit(), VolumeUnit::BaseAsset);

    let linear = find("SOL_USDC-PERPETUAL");
    assert_eq!(linear.market_type(), MarketType::Perpetual);
    assert_eq!(linear.contract_style(), ContractStyle::Linear);
    assert_eq!(linear.contract_size(), Some(0.1));
    assert_eq!(linear.volume_unit(), VolumeUnit::BaseAsset);

    let dated = find("BTC-1JAN27");
    assert_eq!(dated.market_type(), MarketType::Future);
    assert_eq!(dated.expiry(), Some(expiry()));
    assert_eq!(dated.contract_style(), ContractStyle::Inverse);
    assert_eq!(dated.contract_size(), Some(10.0));
    assert_eq!(dated.volume_unit(), VolumeUnit::BaseAsset);

    let linear_dated = find("BTC_USDC-26MAR27");
    assert_eq!(linear_dated.market_type(), MarketType::Future);
    assert_eq!(
        linear_dated.expiry(),
        Some(Expiry::parse("2027-03-26").expect("expiry"))
    );
    assert_eq!(linear_dated.contract_style(), ContractStyle::Linear);
    assert_eq!(linear_dated.volume_unit(), VolumeUnit::BaseAsset);

    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path(), "/api/v2/public/get_instruments");
    assert_eq!(query_param(recorded[0].query(), "currency"), Some("any"));
    assert_eq!(query_param(recorded[0].query(), "expired"), Some("false"));
}

#[test]
fn history_uses_full_identity_and_base_asset_volume_without_multiplier() {
    let (server, requests) = start_routing_server(|request| match request.path() {
        "/api/v2/public/get_tradingview_chart_data" => ("200 OK".to_owned(), chart_body(T0, 3)),
        "/api/v2/public/get_time" => ("200 OK".to_owned(), rpc(json!(now_ms()))),
        _ => ("404 Not Found".to_owned(), b"{}".to_vec()),
    });
    let adapter = mock_adapter(&server);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let cases = [
        spot_key(),
        inverse_perp_key(),
        linear_perp_key(),
        dated_future_key(),
    ];
    for series in &cases {
        let updates = adapter
            .fetch_history(&client, series, 3, Some(T0 + 3 * MINUTE), &cancel)
            .unwrap_or_else(|error| panic!("{} history: {error}", series));
        assert_eq!(updates.len(), 3);
        for (index, update) in updates.iter().enumerate() {
            match update {
                BarUpdate::Closed(returned, bar) => {
                    assert_eq!(returned, series);
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.open(), 100.0 + index as f64);
                    assert_eq!(bar.close(), 100.5 + index as f64);
                    // Deribit chart volume is base currency; contract_size is not a multiplier.
                    assert_eq!(bar.volume(), 1.25 + index as f64);
                }
                other => panic!("{} expected closed bar, got {other:?}", series),
            }
        }
    }
    let recorded = requests.lock().expect("requests").clone();
    let chart_requests: Vec<_> = recorded
        .iter()
        .filter(|request| request.path() == "/api/v2/public/get_tradingview_chart_data")
        .collect();
    assert_eq!(chart_requests.len(), cases.len());
    for (request, series) in chart_requests.iter().zip(cases.iter()) {
        assert_eq!(
            query_param(request.query(), "instrument_name"),
            Some(series.symbol())
        );
        assert_eq!(query_param(request.query(), "resolution"), Some("1"));
        assert!(query_param(request.query(), "start_timestamp").is_some());
        assert!(query_param(request.query(), "end_timestamp").is_some());
    }

    let time_request = adapter.server_time_request().expect("server time request");
    let response = client.send(&time_request, &cancel).expect("time response");
    let server_ms = adapter
        .parse_server_time_response(&response)
        .expect("parse server time");
    assert!((server_ms - now_ms()).abs() < 10_000);
}

#[test]
fn derived_daily_bars_aggregate_base_volume_without_contract_multiplier() {
    let session_open = 8 * HOUR; // Deribit native 1D opens 08:00 UTC
    let ticks: Vec<i64> = (0..48)
        .map(|hour| T0 + session_open + hour * HOUR)
        .collect();
    let open: Vec<f64> = (0..48).map(|hour| 100.0 + hour as f64).collect();
    let body = rpc(json!({
        "ticks": ticks,
        "open": open,
        "high": open.iter().map(|price| price + 2.0).collect::<Vec<_>>(),
        "low": open.iter().map(|price| price - 1.0).collect::<Vec<_>>(),
        "close": open.iter().map(|price| price + 0.5).collect::<Vec<_>>(),
        "volume": vec![1.0; 48],
        "status": "ok"
    }));
    for series in [spot_key(), inverse_perp_key(), dated_future_key()] {
        let daily = SeriesKey::for_market(
            series.venue(),
            series.market_type(),
            series.symbol(),
            series.expiry(),
            Timeframe::D1,
        )
        .expect("daily series");
        let updates = production_adapter()
            .parse_history(&daily, &body)
            .expect("parse daily");
        assert_eq!(updates.len(), 2, "{series}");
        match &updates[0] {
            BarUpdate::Closed(returned, bar) => {
                assert_eq!(returned, &daily);
                assert_eq!(bar.time(), T0 + session_open);
                assert_eq!(
                    bar.volume(),
                    24.0,
                    "contract_size must not scale base volume"
                );
            }
            other => panic!("expected closed daily bar, got {other:?}"),
        }
    }
}

#[test]
fn live_ws_candles_trades_subscription_and_history_for_all_market_types() {
    let cases: [(&str, &str, SeriesKey); 3] = [
        ("BTC_USDT", "BTC_USDT", spot_key()),
        ("BTC-PERPETUAL", "BTC-PERPETUAL", inverse_perp_key()),
        ("BTC-1JAN27", "BTC-1JAN27", dated_future_key()),
    ];
    for (instrument, expected_channel_name, series) in cases {
        let frames = vec![
            ws_candle_frame(instrument, T0 + 9 * MINUTE, 109.0, 2.0),
            ws_candle_frame(instrument, T0 + 10 * MINUTE, 110.5, 3.0),
            ws_trade_frame(instrument, T0 + 10 * MINUTE + 1_000),
        ];
        let (server, record) = start_ws_server(1, frames);
        let adapter =
            DeribitAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "/api/v2"))
                .expect("ws adapter");
        let candle_sub = adapter
            .live_subscription(&series)
            .expect("candle subscription");
        assert_eq!(candle_sub.ws_url.to_string(), server.url("ws", "/api/v2"));
        assert_eq!(
            candle_sub.subscribe_messages,
            vec![
                json!({
                    "jsonrpc": "2.0", "id": 1, "method": "public/subscribe",
                    "params": {"channels": [format!("chart.trades.{expected_channel_name}.1")]}
                })
                .to_string()
            ]
        );
        assert_eq!(candle_sub.keepalive_interval_ms, Some(30_000));
        assert_eq!(
            adapter.keepalive_message(),
            Some(r#"{"jsonrpc":"2.0","id":1,"method":"public/ping"}"#)
        );

        let mut socket = candle_sub
            .open(5_000, &CancelToken::new())
            .expect("ws open");
        let first = match socket.read_message().expect("first frame") {
            WsMessage::Text(text) => adapter
                .handle_ws_message(&series, &text)
                .expect("first parse"),
            other => panic!("unexpected frame: {other:?}"),
        };
        assert_eq!(first.len(), 1);
        assert!(matches!(&first[0], BarUpdate::Forming(returned, bar)
            if returned == &series && bar.time() == T0 + 9 * MINUTE && bar.volume() == 2.0));
        let second = match socket.read_message().expect("second frame") {
            WsMessage::Text(text) => adapter
                .handle_ws_message(&series, &text)
                .expect("second parse"),
            other => panic!("unexpected frame: {other:?}"),
        };
        assert_eq!(second.len(), 2);
        assert!(matches!(&second[0], BarUpdate::Closed(returned, bar)
            if returned == &series && bar.time() == T0 + 9 * MINUTE && bar.close() == 109.0));
        assert!(matches!(&second[1], BarUpdate::Forming(returned, bar)
            if returned == &series && bar.time() == T0 + 10 * MINUTE && bar.volume() == 3.0));
        let trade_msg = match socket.read_message().expect("trade frame") {
            WsMessage::Text(text) => text,
            other => panic!("unexpected frame: {other:?}"),
        };
        let tick_series = SeriesKey::for_market(
            series.venue(),
            series.market_type(),
            series.symbol(),
            series.expiry(),
            Timeframe::Ticks(10),
        )
        .expect("tick series");
        let trades = adapter
            .parse_ws_trades(&tick_series, &trade_msg)
            .expect("parse trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some(format!("{instrument}-1").as_str()));
        let _ = socket.close();
        let recorded = record.lock().expect("ws record").clone();
        assert_eq!(recorded.path, "/api/v2");
        assert_eq!(recorded.subscribe_frames.len(), 1);

        let trade_sub = adapter
            .trade_subscription(&tick_series)
            .expect("trade subscription");
        assert_eq!(
            trade_sub.subscribe_messages,
            vec![
                json!({
                    "jsonrpc": "2.0", "id": 1, "method": "public/subscribe",
                    "params": {"channels": [format!("trades.{expected_channel_name}.100ms")]}
                })
                .to_string()
            ]
        );
        let history = adapter
            .parse_trade_history(&tick_series, &trade_history_body(instrument))
            .expect("parse trade history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].side(), Some(TradeSide::Sell));
        assert_eq!(history[0].id(), Some(format!("{instrument}-2").as_str()));
        let request = adapter
            .trade_history_request(&tick_series, 10, Some(T0))
            .expect("trade history request");
        assert_eq!(
            query_param(
                request
                    .url()
                    .request_target()
                    .split_once('?')
                    .map_or("", |(_, query)| query),
                "instrument_name"
            ),
            Some(expected_channel_name)
        );
    }
}

#[test]
fn expired_dated_future_is_rejected_on_live() {
    let adapter = production_adapter();
    let expired = canonical("BTC-25DEC26", MarketType::Future, Some(past_expiry()))
        .series_key(Timeframe::M1)
        .expect("expired series");
    let errors = [
        adapter.validate_live_series(&expired).err(),
        adapter.history_request(&expired, 1, None).err(),
        adapter.live_subscription(&expired).err(),
        adapter
            .trade_subscription(
                &SeriesKey::for_market(
                    "DERIBIT",
                    MarketType::Future,
                    "BTC-25DEC26",
                    Some(past_expiry()),
                    Timeframe::Ticks(10),
                )
                .expect("expired tick series"),
            )
            .err(),
    ];
    for error in errors {
        let error = error.expect("expired contract must be rejected");
        assert!(
            error.message().contains("expired"),
            "unexpected error: {error}"
        );
    }
}

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() == Some("1")
}

fn live_print(label: &str, result: &str) {
    println!("DERIBIT LIVE {label}: {result}");
}

/// Opt-in live verification of discovery, server time, REST history and WS candle/trade
/// streams for spot, inverse/linear perpetuals and dated futures. Never prints venue prices
/// or writes venue data to the repository.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_deribit_markets() {
    if !live_enabled() {
        println!("SKIP deribit_markets: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = production_adapter();
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    // 1. Discovery: spot + perps + dated futures, options/expired/cbe-routed excluded.
    let symbols = adapter
        .fetch_symbols(&client, &cancel)
        .expect("live discovery");
    let spot_count = symbols
        .iter()
        .filter(|s| s.market_type() == MarketType::Spot)
        .count();
    let perp_count = symbols
        .iter()
        .filter(|s| s.market_type() == MarketType::Perpetual)
        .count();
    let future_count = symbols
        .iter()
        .filter(|s| s.market_type() == MarketType::Future)
        .count();
    assert!(spot_count > 0 && perp_count > 0 && future_count > 0);
    assert!(
        symbols
            .iter()
            .all(|s| s.volume_unit() == VolumeUnit::BaseAsset),
        "all Deribit instruments must use base-asset volume"
    );
    assert!(
        symbols.iter().all(|s| !s.symbol().contains("100000-C")),
        "options must be excluded from discovery"
    );
    assert!(
        symbols
            .iter()
            .filter(|s| s.market_type() == MarketType::Future)
            .all(|s| s.expiry().is_some_and(|e| !e.is_expired_at(now_ms()))),
        "expired futures must be excluded"
    );
    assert_discovery_contract(&adapter, &symbols);
    live_print(
        "discovery",
        &format!(
            "total={} spot={spot_count} perp={perp_count} future={future_count}",
            symbols.len()
        ),
    );

    // 2. Server time.
    let time_request = adapter.server_time_request().expect("server time request");
    let response = client
        .send(&time_request, &cancel)
        .expect("server time response");
    let server_ms = adapter
        .parse_server_time_response(&response)
        .expect("parse server time");
    let skew = (server_ms - now_ms()).abs();
    assert!(skew < 120_000, "server time skew {skew} ms is implausible");
    live_print("server_time", &format!("drift_ms={skew}"));

    // 3. REST history for spot (including Coinbase-routed BTC_USDC), inverse perp,
    //    linear perp and dated future.
    let rest_cases: Vec<(String, SeriesKey)> = vec![
        (
            "BTC_USDC".to_owned(),
            canonical("BTC_USDC", MarketType::Spot, None)
                .series_key(Timeframe::M1)
                .expect("btc_usdc spot"),
        ),
        ("BTC_USDT".to_owned(), spot_key()),
        ("BTC-PERPETUAL".to_owned(), inverse_perp_key()),
        ("SOL_USDC-PERPETUAL".to_owned(), linear_perp_key()),
        ("BTC-1JAN27".to_owned(), dated_future_key()),
    ];
    for (name, series) in &rest_cases {
        let updates = adapter
            .fetch_history(&client, series, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("REST history {name}: {error}"));
        let closed: Vec<_> = updates
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .collect();
        assert!(
            !closed.is_empty(),
            "REST history {name} returned no closed bars"
        );
        assert!(
            closed.len() <= 3,
            "REST history {name} returned too many bars"
        );
        for pair in closed.windows(2) {
            assert!(
                pair[0].time() < pair[1].time(),
                "REST history {name} is not strictly ascending"
            );
            assert_eq!(
                pair[1].time() - pair[0].time(),
                MINUTE,
                "REST history {name} is not consecutive"
            );
        }
        for bar in &closed {
            assert_eq!(Timeframe::M1.bucket_start(bar.time()), Some(bar.time()));
            assert!(bar.volume().is_finite() && bar.volume() >= 0.0);
        }
        live_print(
            "rest_history",
            &format!(
                "{name} closed={} forming={}",
                closed.len(),
                updates.len() - closed.len()
            ),
        );
    }

    // 4. WS candle streams: spot (BTC_USDT), inverse perp and dated future.
    //    Coinbase-routed BTC_USDC has no WS chart.trades channel (REST verified above).
    let ws_candle_cases: [(&str, SeriesKey); 3] = [
        ("BTC_USDT", spot_key()),
        ("BTC-PERPETUAL", inverse_perp_key()),
        ("BTC-1JAN27", dated_future_key()),
    ];
    for (name, series) in &ws_candle_cases {
        let sub = adapter
            .live_subscription(series)
            .unwrap_or_else(|error| panic!("WS subscription {name}: {error}"));
        let ws_cancel = CancelToken::new();
        let cancel_thread = ws_cancel.clone();
        let guard = std::thread::spawn(move || {
            for _ in 0..150 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = sub
            .open(12_000, &ws_cancel)
            .unwrap_or_else(|error| panic!("WS connect {name}: {error}"));
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut messages = 0usize;
        let mut updates = 0usize;
        let mut last_issue: Option<String> = None;
        while Instant::now() < deadline && updates == 0 {
            match socket.read_message() {
                Ok(WsMessage::Text(text)) => {
                    messages += 1;
                    match adapter.handle_ws_message(series, &text) {
                        Ok(list) => {
                            for update in &list {
                                assert_eq!(update.series(), series, "WS series mismatch {name}");
                                match update {
                                    BarUpdate::Closed(_, bar) => assert!(bar.volume().is_finite()),
                                    BarUpdate::Forming(_, bar) => assert!(bar.volume().is_finite()),
                                }
                            }
                            updates += list.len();
                        }
                        Err(error) => last_issue = Some(error.to_string()),
                    }
                }
                Ok(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)) => messages += 1,
                Ok(WsMessage::Close { code, reason }) => {
                    last_issue = Some(format!("server close {code:?} {reason}"));
                    break;
                }
                Err(error) => {
                    last_issue = Some(error.to_string());
                    break;
                }
            }
        }
        ws_cancel.cancel();
        let _ = guard.join();
        let _ = socket.close();
        assert!(
            updates > 0,
            "WS candle {name}: no updates (last issue {last_issue:?})"
        );
        live_print(
            "ws_candle",
            &format!("{name} messages={messages} updates={updates}"),
        );
    }

    // 5. WS trade channel on the actively traded perpetual markets. Coinbase-routed spot
    //    has no trade channel; Deribit spot and dated futures trade too thinly to guarantee
    //    a public trade inside a short smoke window. WS trade parsing for all three market
    //    types is covered deterministically in live_ws_candles_trades_subscription_and_history_for_all_market_types.
    for (name, series) in [
        ("BTC-PERPETUAL", inverse_perp_key()),
        ("SOL_USDC-PERPETUAL", linear_perp_key()),
    ] {
        let tick = SeriesKey::for_market(
            "DERIBIT",
            series.market_type(),
            series.symbol(),
            series.expiry(),
            Timeframe::Ticks(10),
        )
        .expect("tick series");
        let sub = adapter
            .trade_subscription(&tick)
            .unwrap_or_else(|error| panic!("WS trade subscription {name}: {error}"));
        let ws_cancel = CancelToken::new();
        let cancel_thread = ws_cancel.clone();
        let guard = std::thread::spawn(move || {
            for _ in 0..150 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = sub
            .open(12_000, &ws_cancel)
            .unwrap_or_else(|error| panic!("WS trade connect {name}: {error}"));
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut messages = 0usize;
        let mut trades = 0usize;
        let mut last_issue: Option<String> = None;
        while Instant::now() < deadline && trades == 0 {
            match socket.read_message() {
                Ok(WsMessage::Text(text)) => {
                    messages += 1;
                    match adapter.parse_ws_trades(&tick, &text) {
                        Ok(list) => trades += list.len(),
                        Err(error) => last_issue = Some(error.to_string()),
                    }
                }
                Ok(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)) => messages += 1,
                Ok(WsMessage::Close { code, reason }) => {
                    last_issue = Some(format!("server close {code:?} {reason}"));
                    break;
                }
                Err(error) => {
                    last_issue = Some(error.to_string());
                    break;
                }
            }
        }
        ws_cancel.cancel();
        let _ = guard.join();
        let _ = socket.close();
        assert!(
            trades > 0,
            "WS trade {name}: no trades (last issue {last_issue:?})"
        );
        live_print(
            "ws_trade",
            &format!("{name} messages={messages} trades={trades}"),
        );
    }

    // 6. Expired contract guard on live.
    let expired = canonical("BTC-25DEC26", MarketType::Future, Some(past_expiry()))
        .series_key(Timeframe::M1)
        .expect("expired key");
    let error = adapter
        .validate_live_series(&expired)
        .expect_err("expired contract must be rejected");
    assert!(error.message().contains("expired"), "{error}");
    live_print("expired_guard", "rejected");
}
