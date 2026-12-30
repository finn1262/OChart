//! Coinbase spot, CFM Perp and CFM dated futures market tests.
//!
//! Deterministic tests use synthetic provider-shaped payloads and local mock HTTP/WebSocket
//! servers. The opt-in live smoke test runs only with OCHART_LIVE_SMOKE=1, prints counts only
//! and never writes venue data into the repository.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{start_http_server, start_ws_server};
use ochart_adapters::{
    CoinbaseAdapter, ContractStyle, Expiry, MarketType, VenueAdapter, VolumeUnit,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, HttpClient, WsMessage};

const T0_SECS: i64 = 1_767_225_600;
const MINUTE: i64 = 60;
const FIVE_MINUTE: i64 = 300;
const PERP: &str = "BIP-20DEC30-CDE";
const DATED: &str = "BIT-29JAN27-CDE";
const SPOT: &str = "BTC-USD";

fn adapter(rest: &str, ws: &str) -> CoinbaseAdapter {
    CoinbaseAdapter::with_endpoints(rest, ws).expect("coinbase adapter")
}

fn future_product(
    product_id: &str,
    display_name: &str,
    root_unit: &str,
    contract_expiry: &str,
    contract_size: &str,
    funding_rate: &str,
    non_crypto: bool,
) -> serde_json::Value {
    serde_json::json!({
        "product_id": product_id,
        "product_type": "FUTURE",
        "display_name": display_name,
        "status": "",
        "trading_disabled": false,
        "is_disabled": false,
        "quote_currency_id": "USD",
        "base_currency_id": "",
        "future_product_details": {
            "venue": "cde",
            "contract_code": &product_id[..3],
            "contract_expiry": contract_expiry,
            "contract_size": contract_size,
            "contract_root_unit": root_unit,
            "funding_rate": funding_rate,
            "non_crypto": non_crypto,
            "futures_asset_type": if non_crypto { "FUTURES_ASSET_TYPE_STOCKS" } else { "FUTURES_ASSET_TYPE_CRYPTO" },
            "sector": if non_crypto { "FUTURES_SECTOR_CORPORATE" } else { "FUTURES_SECTOR_CRYPTO" }
        }
    })
}

fn spot_product(product_id: &str) -> serde_json::Value {
    serde_json::json!({
        "product_id": product_id,
        "product_type": "SPOT",
        "base_currency_id": "BTC",
        "quote_currency_id": "USD",
        "status": "online",
        "trading_disabled": false,
        "is_disabled": false
    })
}

fn candles_body(volume: &str, count: usize) -> Vec<u8> {
    // Advanced Trade returns candles newest first.
    let candles: Vec<serde_json::Value> = (0..count)
        .rev()
        .map(|index| {
            let start = T0_SECS + index as i64 * MINUTE;
            serde_json::json!({
                "start": start.to_string(),
                "open": "100.0",
                "high": "102.0",
                "low": "99.0",
                "close": "101.0",
                "volume": volume
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({ "candles": candles })).expect("json")
}

fn http_pages(
    pages: Vec<(String, Vec<u8>)>,
) -> (common::TestServer, Arc<Mutex<Vec<common::TestRequest>>>) {
    start_http_server(pages)
}

#[test]
fn discovery_filters_crypto_active_spot_perp_and_dated_futures() {
    let spot_page = serde_json::json!({
        "products": [spot_product(SPOT), spot_product("ETH-USD")],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let future_page = serde_json::json!({
        "products": [
            future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false),
            future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.01", "", false),
            future_product("PEP-20DEC30-CDE", "1000PEPE Perp", "PEPE", "2030-12-20T16:00:00Z", "100000", "0.000019", false),
            future_product("MU-31JAN89-CDE", "MU Perp", "CDEMU", "2089-01-31T06:00:00Z", "0.01", "0.000015", true),
            future_product("SOL-29JAN27-CDE", "SOL 29-Jan 27", "SOL", "2027-01-29T16:00:00Z", "5", "", false),
            {
                "product_id": "DIS-29JAN27-CDE",
                "product_type": "FUTURE",
                "display_name": "DIS 29-Jan 27",
                "is_disabled": true,
                "trading_disabled": false,
                "future_product_details": { "non_crypto": false, "contract_expiry": "2027-01-29T16:00:00Z" }
            },
            future_product("OLD-29JAN25-CDE", "OLD 29-Jan 25", "OLD", "2025-01-29T16:00:00Z", "1", "", false)
        ],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let (server, _requests) = http_pages(vec![
        ("200 OK".to_owned(), spot_page.into_bytes()),
        ("200 OK".to_owned(), future_page.into_bytes()),
    ]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&server.url("http", ""), "ws://127.0.0.1:1");
    let symbols = adapter.fetch_symbols(&client, &cancel).expect("discovery");

    assert_eq!(
        symbols.len(),
        6,
        "2 spot + 2 crypto perps + 2 crypto dated futures"
    );
    let spot = symbols.iter().find(|s| s.symbol() == SPOT).expect("spot");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.expiry(), None);
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    assert_eq!(spot.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(spot.contract_size(), None);
    assert_eq!(spot.description(), "BTC / USD");

    let perp = symbols.iter().find(|s| s.symbol() == PERP).expect("perp");
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert_eq!(perp.expiry(), None);
    assert_eq!(perp.contract_style(), ContractStyle::Linear);
    assert_eq!(perp.volume_unit(), VolumeUnit::Contracts);
    assert_eq!(perp.contract_size(), Some(0.01));
    assert_eq!(perp.display_name(), "BTC Perp");
    assert_eq!(perp.base(), "BTC");
    assert_eq!(perp.quote(), "USD");

    let dated = symbols.iter().find(|s| s.symbol() == DATED).expect("dated");
    assert_eq!(dated.market_type(), MarketType::Future);
    assert_eq!(
        dated.expiry(),
        Some(Expiry::parse("2027-01-29").expect("expiry"))
    );
    assert_eq!(dated.contract_style(), ContractStyle::Linear);
    assert_eq!(dated.volume_unit(), VolumeUnit::Contracts);
    assert_eq!(dated.contract_size(), Some(0.01));
    assert_eq!(dated.display_name(), "BTC 29-Jan 27");
    assert_eq!(dated.description(), "BTC 29-Jan 27 Future");

    // Direct identity resolution agrees with discovery for both derivatives and spot.
    assert_eq!(
        adapter.canonical_instrument(PERP, MarketType::Perpetual, None),
        Some(perp.clone())
    );
    assert_eq!(
        adapter.canonical_instrument(DATED, MarketType::Future, dated.expiry()),
        Some(dated.clone())
    );
    assert_eq!(adapter.canonical_symbol(DATED), Some(dated.clone()));
    assert!(
        adapter
            .canonical_instrument(DATED, MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument(SPOT, MarketType::Future, dated.expiry())
            .is_none()
    );
    assert_ne!(
        spot.series_key(Timeframe::M1).expect("spot key"),
        perp.series_key(Timeframe::M1).expect("perp key")
    );

    // Discovery contract: every listed symbol validates, builds history requests and streams.
    for symbol in &symbols {
        assert_eq!(
            adapter.canonical_symbol(symbol.symbol()).as_ref(),
            Some(symbol)
        );
        for timeframe in Timeframe::ALL {
            let series = symbol.series_key(timeframe).expect("series key");
            adapter.validate_series(&series).expect("validate");
            if adapter.descriptor().interval(timeframe).is_some() {
                adapter
                    .history_request(&series, 1, None)
                    .expect("history request");
            }
        }
        let m5 = symbol.series_key(Timeframe::M5).expect("m5 series");
        let sub = adapter.live_subscription(&m5).expect("live subscription");
        assert!(sub.subscribe_messages[0].contains(symbol.venue_symbol()));
        assert!(sub.subscribe_messages[0].contains("\"candles\""));
    }
}

#[test]
fn futures_history_normalises_contract_volume_centrally() {
    let perp_page = serde_json::json!({
        "products": [
            future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false)
        ],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let future_page = serde_json::json!({
        "products": [
            future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.1", "", false)
        ],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let (server, requests) = http_pages(vec![
        ("200 OK".to_owned(), perp_page.into_bytes()),
        ("200 OK".to_owned(), future_page.into_bytes()),
        ("200 OK".to_owned(), candles_body("23.0", 3)),
        ("200 OK".to_owned(), candles_body("7.0", 3)),
        ("200 OK".to_owned(), candles_body("5.71354743", 3)),
    ]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&server.url("http", ""), "ws://127.0.0.1:1");
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let perp = listed.iter().find(|s| s.symbol() == PERP).expect("perp");
    let dated = listed.iter().find(|s| s.symbol() == DATED).expect("dated");
    let spot = adapter.canonical_symbol(SPOT).expect("spot");

    for (symbol, expected_volume) in [(perp, 0.23), (dated, 0.7), (&spot, 5.71354743)] {
        let series = symbol.series_key(Timeframe::M1).expect("m1 series");
        let updates = adapter
            .fetch_history(&client, &series, 3, None, &cancel)
            .expect("history");
        assert_eq!(updates.len(), 3);
        for (index, update) in updates.iter().enumerate() {
            assert_eq!(update.series(), &series);
            match update {
                BarUpdate::Closed(_, bar) => {
                    assert_eq!(bar.time(), (T0_SECS + index as i64 * MINUTE) * 1_000);
                    assert!(
                        (bar.volume() - expected_volume).abs() < 1e-9,
                        "{} volume {} expected {}",
                        symbol.symbol(),
                        bar.volume(),
                        expected_volume
                    );
                }
                other => panic!("expected closed bar, got {other:?}"),
            }
        }
    }
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 5);
    assert!(recorded[0].target.contains("limit=250"));
    assert!(recorded[1].target.contains("product_type=FUTURE&limit=100"));
    assert!(
        recorded[2]
            .target
            .contains(&format!("/products/{PERP}/candles"))
    );
    assert!(
        recorded[3]
            .target
            .contains(&format!("/products/{DATED}/candles"))
    );
    assert!(
        recorded[4]
            .target
            .contains(&format!("/products/{SPOT}/candles"))
    );
}

#[test]
fn direct_future_input_enriches_contract_size_via_product_endpoint() {
    let product = future_product(
        PERP,
        "BTC Perp",
        "BTC",
        "2089-12-30T16:00:00Z",
        "0.01",
        "0.000009",
        false,
    );
    let (server, requests) = http_pages(vec![
        (
            "200 OK".to_owned(),
            serde_json::to_vec(&product).expect("json"),
        ),
        ("200 OK".to_owned(), candles_body("23.0", 2)),
    ]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&server.url("http", ""), "ws://127.0.0.1:1");
    let canonical = adapter
        .canonical_instrument(PERP, MarketType::Perpetual, None)
        .expect("direct perp identity");
    assert_eq!(canonical.volume_unit(), VolumeUnit::Contracts);
    assert_eq!(canonical.contract_size(), None);
    let series = canonical.series_key(Timeframe::M1).expect("series");
    let updates = adapter
        .fetch_history(&client, &series, 2, None, &cancel)
        .expect("history");
    assert_eq!(updates.len(), 2);
    for update in updates {
        match update {
            BarUpdate::Closed(_, bar) => assert!((bar.volume() - 0.23).abs() < 1e-9),
            other => panic!("expected closed bar, got {other:?}"),
        }
    }
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0].path(),
        format!("/api/v3/brokerage/market/products/{PERP}")
    );
    assert_eq!(
        recorded[1].path(),
        format!("/api/v3/brokerage/market/products/{PERP}/candles")
    );
}

#[test]
fn expired_dated_future_is_rejected_on_live() {
    let adapter = adapter("http://127.0.0.1:1", "ws://127.0.0.1:1");
    let expiry = Expiry::parse("2020-01-01").expect("expiry");
    let series = SeriesKey::for_market(
        "COINBASE",
        MarketType::Future,
        "OLD-01JAN20-CDE",
        Some(expiry),
        Timeframe::M1,
    )
    .expect("expired series key");
    let error = adapter
        .validate_live_series(&series)
        .expect_err("expired live series");
    assert!(error.message().contains("expired"), "{}", error.message());
    assert!(adapter.live_subscription(&series).is_err());
    let tick = SeriesKey::for_market(
        "COINBASE",
        MarketType::Future,
        "OLD-01JAN20-CDE",
        Some(expiry),
        Timeframe::Ticks(10),
    )
    .expect("expired tick key");
    assert!(adapter.trade_subscription(&tick).is_err());
    assert!(adapter.parse_ws_trades(&tick, "{}").is_err());
    assert!(adapter.history_request(&series, 1, None).is_err());
}

fn candle_frame(product: &str, event_type: &str, start_secs: i64, volume: &str) -> String {
    serde_json::json!({
        "channel": "candles",
        "events": [{
            "type": event_type,
            "candles": [{
                "start": start_secs.to_string(),
                "open": "100.0",
                "high": "102.0",
                "low": "99.0",
                "close": "101.0",
                "volume": volume,
                "product_id": product
            }]
        }]
    })
    .to_string()
}

fn open_and_collect(
    adapter: &dyn VenueAdapter,
    series: &SeriesKey,
    message_count: usize,
) -> Vec<BarUpdate> {
    let subscription = adapter.live_subscription(series).expect("subscription");
    let cancel = CancelToken::new();
    let mut socket = subscription
        .open(5_000, &cancel)
        .unwrap_or_else(|error| panic!("ws open failed: {error}"));
    let mut updates = Vec::new();
    for _ in 0..message_count {
        match socket.read_message().expect("read message") {
            WsMessage::Text(text) => {
                updates.extend(
                    adapter
                        .handle_ws_message(series, &text)
                        .unwrap_or_else(|error| panic!("ws parse failed: {error}")),
                );
            }
            WsMessage::Ping(_) | WsMessage::Pong(_) => {}
            other => panic!("unexpected ws message: {other:?}"),
        }
    }
    let _ = socket.close();
    updates
}

#[test]
fn live_m5_candles_ws_updates_for_perp_and_dated_future() {
    let future_page = serde_json::json!({
        "products": [
            future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false),
            future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.01", "", false)
        ],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let (http, _requests) = http_pages(vec![("200 OK".to_owned(), future_page.into_bytes())]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let start = T0_SECS / FIVE_MINUTE * FIVE_MINUTE;
    let snapshot = serde_json::json!({
        "channel": "candles",
        "events": [{
            "type": "snapshot",
            "candles": [
                { "start": (start - FIVE_MINUTE).to_string(), "open": "90.0", "high": "92.0", "low": "89.0", "close": "91.0", "volume": "10.0", "product_id": DATED },
                { "start": start.to_string(), "open": "100.0", "high": "102.0", "low": "99.0", "close": "101.0", "volume": "23.0", "product_id": DATED },
                { "start": (start + FIVE_MINUTE).to_string(), "open": "999.0", "high": "999.0", "low": "999.0", "close": "999.0", "volume": "99.0", "product_id": PERP }
            ]
        }]
    })
    .to_string();
    let frames = vec![
        snapshot,
        candle_frame(DATED, "update", start, "31.0"),
        candle_frame(DATED, "update", start + FIVE_MINUTE, "4.0"),
        candle_frame(PERP, "update", start, "500.0"),
    ];
    let (ws, record) = start_ws_server(1, frames);
    let adapter = adapter(&http.url("http", ""), &ws.url("ws", ""));
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let perp = listed.iter().find(|s| s.symbol() == PERP).expect("perp");
    let dated = listed.iter().find(|s| s.symbol() == DATED).expect("dated");
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert_eq!(perp.contract_size(), Some(0.01));
    let series = dated.series_key(Timeframe::M5).expect("m5 series");
    let updates = open_and_collect(&adapter, &series, 4);
    assert_eq!(updates.len(), 4);
    for update in &updates {
        assert_eq!(update.series(), &series);
    }
    match &updates[0] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), start * 1_000);
            assert!(
                (bar.volume() - 0.23).abs() < 1e-9,
                "contract volume normalisation"
            );
        }
        other => panic!("expected forming snapshot bar, got {other:?}"),
    }
    match &updates[1] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), start * 1_000);
            assert!((bar.volume() - 0.31).abs() < 1e-9);
        }
        other => panic!("expected forming update bar, got {other:?}"),
    }
    match &updates[2] {
        BarUpdate::Closed(_, bar) => {
            assert_eq!(bar.time(), start * 1_000);
            assert!((bar.volume() - 0.31).abs() < 1e-9);
        }
        other => panic!("expected closed rollover bar, got {other:?}"),
    }
    match &updates[3] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), (start + FIVE_MINUTE) * 1_000);
            assert!((bar.volume() - 0.04).abs() < 1e-9);
        }
        other => panic!("expected next forming bar, got {other:?}"),
    }
    let recorded = record.lock().expect("ws record");
    assert_eq!(recorded.subscribe_frames.len(), 1);
    assert_eq!(
        recorded.subscribe_frames[0],
        format!("{{\"type\":\"subscribe\",\"product_ids\":[\"{DATED}\"],\"channel\":\"candles\"}}")
    );
}

#[test]
fn live_market_trades_ws_updates_for_futures() {
    let future_page = serde_json::json!({
        "products": [
            future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false),
            future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.01", "", false)
        ],
        "pagination": { "next_cursor": "", "has_next": false }
    })
    .to_string();
    let (http, _requests) = http_pages(vec![("200 OK".to_owned(), future_page.into_bytes())]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let t0 = "2026-01-01T00:09:10Z";
    let t1 = "2026-01-01T00:10:05Z";
    let first = serde_json::json!({
        "channel": "market_trades",
        "events": [{
            "type": "update",
            "trades": [{ "product_id": DATED, "trade_id": "1", "price": "100.0", "size": "23.0", "time": t0, "side": "BUY" }]
        }]
    })
    .to_string();
    let rollover = serde_json::json!({
        "channel": "market_trades",
        "events": [{
            "type": "update",
            "trades": [{ "product_id": DATED, "trade_id": "2", "price": "105.0", "size": "4.0", "time": t1, "side": "SELL" }]
        }]
    })
    .to_string();
    let (ws, record) = start_ws_server(1, vec![first, rollover]);
    let adapter = adapter(&http.url("http", ""), &ws.url("ws", ""));
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let dated = listed.iter().find(|s| s.symbol() == DATED).expect("dated");
    let series = dated.series_key(Timeframe::M1).expect("m1 series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 3);
    for update in &updates {
        assert_eq!(update.series(), &series);
    }
    match &updates[0] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), T0_SECS * 1_000 + 9 * MINUTE * 1_000);
            assert!(
                (bar.volume() - 0.23).abs() < 1e-9,
                "trade-built volume must be base-normalised"
            );
        }
        other => panic!("expected forming, got {other:?}"),
    }
    match &updates[1] {
        BarUpdate::Closed(_, bar) => {
            assert_eq!(bar.time(), T0_SECS * 1_000 + 9 * MINUTE * 1_000);
            assert!((bar.volume() - 0.23).abs() < 1e-9);
        }
        other => panic!("expected closed, got {other:?}"),
    }
    match &updates[2] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), T0_SECS * 1_000 + 10 * MINUTE * 1_000);
            assert!((bar.volume() - 0.04).abs() < 1e-9);
        }
        other => panic!("expected forming, got {other:?}"),
    }
    let recorded = record.lock().expect("ws record");
    assert_eq!(
        recorded.subscribe_frames[0],
        format!(
            "{{\"type\":\"subscribe\",\"product_ids\":[\"{DATED}\"],\"channel\":\"market_trades\"}}"
        )
    );
}

/// Opt-in live smoke: verifies REST history and WS updates for spot, BTC Perp and a dated BTC
/// future. Prints counts only (no prices, payloads or files).
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_spot_perp_and_dated_futures_smoke() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        println!("SKIP live_spot_perp_and_dated_futures_smoke: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = CoinbaseAdapter::new().expect("coinbase adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let listed = adapter
        .fetch_symbols(&client, &cancel)
        .expect("fetch_symbols");
    let perp_count = listed
        .iter()
        .filter(|s| s.market_type() == MarketType::Perpetual)
        .count();
    let future_count = listed
        .iter()
        .filter(|s| s.market_type() == MarketType::Future)
        .count();
    assert!(perp_count > 0, "no CFM Perp products discovered");
    assert!(future_count > 0, "no CFM dated futures discovered");
    let spot = listed
        .iter()
        .find(|s| s.symbol() == SPOT)
        .expect("spot listed");
    let perp = listed
        .iter()
        .find(|s| s.symbol() == PERP)
        .expect("btc perp listed");
    let future = listed
        .iter()
        .find(|s| s.symbol() == DATED)
        .expect("btc dated listed");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert_eq!(perp.contract_size(), Some(0.01));
    assert_eq!(future.market_type(), MarketType::Future);
    assert_eq!(
        future.expiry(),
        Some(Expiry::parse("2027-01-29").expect("expiry"))
    );
    assert_eq!(future.contract_size(), Some(0.01));
    println!(
        "DISCOVERY OK listed={} perps={} dated={}",
        listed.len(),
        perp_count,
        future_count
    );

    let instruments = [
        (
            "spot",
            adapter.canonical_symbol(SPOT).expect("spot"),
            SPOT.to_owned(),
        ),
        (
            "perp",
            adapter
                .canonical_instrument(PERP, MarketType::Perpetual, None)
                .expect("btc perp"),
            PERP.to_owned(),
        ),
        (
            "future",
            adapter
                .canonical_instrument(
                    DATED,
                    MarketType::Future,
                    Some(Expiry::parse("2027-01-29").expect("expiry")),
                )
                .expect("btc dated future"),
            DATED.to_owned(),
        ),
    ];
    for (kind, symbol, expected_product) in instruments {
        assert_eq!(symbol.venue_symbol(), expected_product);
        assert_eq!(
            symbol.market_type(),
            if kind == "spot" {
                MarketType::Spot
            } else if kind == "perp" {
                MarketType::Perpetual
            } else {
                MarketType::Future
            }
        );
        let m1 = symbol.series_key(Timeframe::M1).expect("m1 series");
        let updates = adapter
            .fetch_history(&client, &m1, 10, None, &cancel)
            .unwrap_or_else(|error| panic!("{kind}: M1 history failed: {error}"));
        let closed = updates
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .count();
        let forming = updates.len() - closed;
        assert!(closed > 0, "{kind}: M1 history returned no closed bars");
        assert!(closed <= 10, "{kind}: M1 history exceeded requested bars");
        for pair in updates.windows(2) {
            assert_eq!(pair[0].series(), &m1, "{kind}: series identity mismatch");
            assert_eq!(pair[1].series(), &m1, "{kind}: series identity mismatch");
        }

        let m5 = symbol.series_key(Timeframe::M5).expect("m5 series");
        let subscription = adapter
            .live_subscription(&m5)
            .unwrap_or_else(|error| panic!("{kind}: live subscription failed: {error}"));
        assert!(subscription.subscribe_messages[0].contains(&expected_product));
        let cancel_ws = CancelToken::new();
        let cancel_thread = cancel_ws.clone();
        let watchdog = std::thread::spawn(move || {
            for _ in 0..200 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = subscription
            .open(12_000, &cancel_ws)
            .unwrap_or_else(|error| panic!("{kind}: WS connect failed: {error}"));
        let started = Instant::now();
        let deadline = started + Duration::from_secs(20);
        let mut messages = 0usize;
        let mut live_updates = 0usize;
        let mut last_issue: Option<String> = None;
        while live_updates == 0 && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(WsMessage::Text(text))) => {
                    messages += 1;
                    match adapter.handle_ws_message(&m5, &text) {
                        Ok(list) => {
                            for update in &list {
                                assert_eq!(update.series(), &m5, "{kind}: WS series mismatch");
                            }
                            live_updates += list.len();
                        }
                        Err(error) => last_issue = Some(error.to_string()),
                    }
                }
                Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)))
                | Ok(None) => continue,
                Ok(Some(WsMessage::Close { .. })) => break,
                Err(error) => {
                    last_issue = Some(error.to_string());
                    break;
                }
            }
        }
        cancel_ws.cancel();
        let _ = socket.close();
        let _ = watchdog.join();
        assert!(
            live_updates > 0,
            "{kind}: no WS updates after {messages} messages (last issue: {last_issue:?})"
        );
        println!(
            "LIVE MARKET OK {kind} {expected_product}: REST M1 closed={closed} forming={forming} | WS messages={messages} updates={live_updates} elapsed_ms={}",
            started.elapsed().as_millis()
        );
    }
}

#[test]
fn malformed_contract_expiry_utf8_never_panics() {
    let adapter = adapter("http://127.0.0.1:1", "ws://127.0.0.1:1");
    for expiry in [
        "2027-01-€",
        "€€2027-01",
        "2027-€1-29T16:00:00Z",
        "20€7-01-29T16:00:00Z",
        "€€€€€€€€€€",
    ] {
        let body = serde_json::json!({
            "products": [future_product(DATED, "BTC 29-Jan 27", "BTC", expiry, "0.01", "", false)]
        })
        .to_string();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            adapter.parse_symbols(body.as_bytes())
        }));
        assert!(result.is_ok(), "panicked on contract_expiry {expiry:?}");
        assert!(
            result.expect("no panic").expect("parse").is_empty(),
            "accepted malformed contract_expiry {expiry:?}"
        );
    }
}

#[test]
fn futures_trade_feed_and_trade_bars_normalise_contract_sizes() {
    let future_page = serde_json::json!({
    "products": [
        future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false)
    ],
    "pagination": { "next_cursor": "", "has_next": false }
})
.to_string();
    let (http, _requests) = http_pages(vec![("200 OK".to_owned(), future_page.into_bytes())]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&http.url("http", ""), "ws://127.0.0.1:1");
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let perp = listed.iter().find(|s| s.symbol() == PERP).expect("perp");

    let tick = perp.series_key(Timeframe::Ticks(10)).expect("tick series");
    let trade_sub = adapter
        .trade_subscription(&tick)
        .expect("trade subscription");
    assert_eq!(
        trade_sub.subscribe_messages[0],
        format!(
            "{{\"type\":\"subscribe\",\"product_ids\":[\"{PERP}\"],\"channel\":\"market_trades\"}}"
        )
    );
    let ws_trade = serde_json::json!({
        "channel": "market_trades",
        "events": [{
            "type": "update",
            "trades": [{
                "product_id": PERP,
                "trade_id": "1",
                "price": "48765",
                "size": "23.0",
                "time": "2026-01-01T00:09:10Z",
                "side": "BUY"
            }]
        }]
    })
    .to_string();
    let trades = adapter
        .parse_ws_trades(&tick, &ws_trade)
        .expect("ws trades");
    assert_eq!(trades.len(), 1);
    assert!((trades[0].quantity() - 0.23).abs() < 1e-9);

    let history_body = serde_json::json!({
        "trades": [{
            "product_id": PERP,
            "trade_id": "1",
            "price": "48765",
            "size": "23.0",
            "time": "2026-01-01T00:09:10Z",
            "side": "BUY"
        }]
    })
    .to_string();
    let history = adapter
        .parse_trade_history(&tick, history_body.as_bytes())
        .expect("trade history");
    assert_eq!(history.len(), 1);
    assert!((history[0].quantity() - 0.23).abs() < 1e-9);

    let m1 = perp.series_key(Timeframe::M1).expect("m1 series");
    let snapshot = serde_json::json!({
    "channel": "market_trades",
    "events": [{
        "type": "snapshot",
        "trades": [
            {"product_id": PERP, "trade_id": "1", "price": "100.0", "size": "10.0", "time": "2026-01-01T00:09:10Z"},
            {"product_id": PERP, "trade_id": "2", "price": "102.0", "size": "13.0", "time": "2026-01-01T00:09:20Z"}
        ]
    }]
})
.to_string();
    let updates = adapter
        .handle_ws_message(&m1, &snapshot)
        .expect("snapshot trades");
    assert_eq!(updates.len(), 1);
    match &updates[0] {
        BarUpdate::Forming(_, bar) => {
            assert!(
                (bar.volume() - 0.23).abs() < 1e-9,
                "snapshot trade bar base volume"
            );
        }
        other => panic!("expected forming, got {other:?}"),
    }

    // Without discovery/history enrichment, direct input fails explicitly instead of guessing
    // a contract multiplier.
    let fresh = CoinbaseAdapter::with_endpoints("http://127.0.0.1:1", "ws://127.0.0.1:1")
        .expect("fresh adapter");
    let direct = fresh
        .canonical_instrument(PERP, MarketType::Perpetual, None)
        .expect("direct perp identity");
    let direct_m1 = direct.series_key(Timeframe::M1).expect("direct series");
    let error = fresh
        .handle_ws_message(&direct_m1, &snapshot)
        .expect_err("contract size missing");
    assert!(error.message().contains("contract_size"));
}

#[test]
fn candles_ack_resets_only_the_acknowledged_series() {
    let future_page = serde_json::json!({
    "products": [
        future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false),
        future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.01", "", false)
    ],
    "pagination": { "next_cursor": "", "has_next": false }
})
.to_string();
    let (http, _requests) = http_pages(vec![("200 OK".to_owned(), future_page.into_bytes())]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&http.url("http", ""), "ws://127.0.0.1:1");
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let perp = listed.iter().find(|s| s.symbol() == PERP).expect("perp");
    let dated = listed.iter().find(|s| s.symbol() == DATED).expect("dated");
    let perp_m5 = perp.series_key(Timeframe::M5).expect("perp m5");
    let dated_m5 = dated.series_key(Timeframe::M5).expect("dated m5");
    let start = T0_SECS / FIVE_MINUTE * FIVE_MINUTE;

    for (series, product) in [(&perp_m5, PERP), (&dated_m5, DATED)] {
        let updates = adapter
            .handle_ws_message(series, &candle_frame(product, "update", start, "10.0"))
            .expect("initial candle");
        assert_eq!(updates.len(), 1);
    }
    let ack = serde_json::json!({
        "channel": "subscriptions",
        "events": [{"subscriptions": {"candles": [PERP]}}]
    })
    .to_string();
    assert!(
        adapter
            .handle_ws_message(&perp_m5, &ack)
            .expect("perp ack")
            .is_empty()
    );

    let perp_after = adapter
        .handle_ws_message(&perp_m5, &candle_frame(PERP, "update", start, "20.0"))
        .expect("perp after ack");
    assert_eq!(perp_after.len(), 1);
    match &perp_after[0] {
        BarUpdate::Forming(_, bar) => assert!((bar.volume() - 0.2).abs() < 1e-9),
        other => panic!("expected fresh forming, got {other:?}"),
    }

    // DATED still holds its forming state: advancing one bucket closes 0.1 and opens 0.4.
    let dated_after = adapter
        .handle_ws_message(
            &dated_m5,
            &candle_frame(DATED, "update", start + FIVE_MINUTE, "40.0"),
        )
        .expect("dated after ack");
    assert_eq!(dated_after.len(), 2);
    assert!(
        matches!(&dated_after[0], BarUpdate::Closed(_, bar) if (bar.volume() - 0.1).abs() < 1e-9)
    );
    assert!(
        matches!(&dated_after[1], BarUpdate::Forming(_, bar) if (bar.volume() - 0.4).abs() < 1e-9)
    );
}

#[test]
fn trade_ack_resets_only_the_acknowledged_series() {
    let future_page = serde_json::json!({
    "products": [
        future_product(PERP, "BTC Perp", "BTC", "2089-12-30T16:00:00Z", "0.01", "0.000009", false),
        future_product(DATED, "BTC 29-Jan 27", "BTC", "2027-01-29T16:00:00Z", "0.01", "", false)
    ],
    "pagination": { "next_cursor": "", "has_next": false }
})
.to_string();
    let (http, _requests) = http_pages(vec![("200 OK".to_owned(), future_page.into_bytes())]);
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let adapter = adapter(&http.url("http", ""), "ws://127.0.0.1:1");
    let listed = adapter.fetch_symbols(&client, &cancel).expect("discovery");
    let perp = listed.iter().find(|s| s.symbol() == PERP).expect("perp");
    let dated = listed.iter().find(|s| s.symbol() == DATED).expect("dated");
    let perp_m1 = perp.series_key(Timeframe::M1).expect("perp m1");
    let dated_m1 = dated.series_key(Timeframe::M1).expect("dated m1");
    let t0 = "2026-01-01T00:09:10Z";
    let t1 = "2026-01-01T00:10:05Z";
    let trade_frame = |product: &str, size: &str, time: &str, id: &str| {
        serde_json::json!({
            "channel": "market_trades",
            "events": [{
                "type": "update",
                "trades": [{
                    "product_id": product,
                    "trade_id": id,
                    "price": "100.0",
                    "size": size,
                    "time": time,
                    "side": "BUY"
                }]
            }]
        })
        .to_string()
    };

    for (series, product, id) in [(&perp_m1, PERP, "1"), (&dated_m1, DATED, "2")] {
        let updates = adapter
            .handle_ws_message(series, &trade_frame(product, "10.0", t0, id))
            .expect("initial trade");
        assert_eq!(updates.len(), 1);
    }
    let ack = serde_json::json!({
        "channel": "subscriptions",
        "events": [{"subscriptions": {"market_trades": [PERP]}}]
    })
    .to_string();
    assert!(
        adapter
            .handle_ws_message(&perp_m1, &ack)
            .expect("perp ack")
            .is_empty()
    );

    let perp_after = adapter
        .handle_ws_message(&perp_m1, &trade_frame(PERP, "20.0", t0, "3"))
        .expect("perp after ack");
    assert_eq!(perp_after.len(), 1);
    match &perp_after[0] {
        BarUpdate::Forming(_, bar) => assert!((bar.volume() - 0.2).abs() < 1e-9),
        other => panic!("expected fresh forming, got {other:?}"),
    }

    let dated_after = adapter
        .handle_ws_message(&dated_m1, &trade_frame(DATED, "40.0", t1, "4"))
        .expect("dated after ack");
    assert_eq!(dated_after.len(), 2);
    assert!(
        matches!(&dated_after[0], BarUpdate::Closed(_, bar) if (bar.volume() - 0.1).abs() < 1e-9)
    );
    assert!(
        matches!(&dated_after[1], BarUpdate::Forming(_, bar) if (bar.volume() - 0.4).abs() < 1e-9)
    );
}
