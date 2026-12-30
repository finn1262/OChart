//! Deterministic mock and opt-in live smoke tests for OKX multi-market coverage.
//!
//! Deterministic tests bind ephemeral 127.0.0.1 mock servers with synthetic provider-shaped
//! payloads; no real venue data is committed. The opt-in live smoke test runs only with
//! OCHART_LIVE_SMOKE=1 and never writes venue data to the repository.

mod common;

use std::time::Duration;

use common::{start_http_server, start_ws_server};
use ochart_adapters::{
    CanonicalSymbol, ContractStyle, Expiry, MarketType, OkxAdapter, VenueAdapter, VolumeUnit,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe, Trade};
use ochart_net::{CancelToken, HttpClient, WsMessage};

const T0: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;
const FUTURE_EXPIRY: &str = "2027-03-26";
const FUTURE_INST_ID: &str = "BTC-USD_UM-270326";

fn json_ok(data: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"code": "0", "msg": "", "data": data})).expect("json")
}

fn spot_instruments() -> Vec<u8> {
    json_ok(serde_json::json!([
        {
            "instId": "BTC-USDT", "instType": "SPOT", "baseCcy": "BTC", "quoteCcy": "USDT",
            "state": "live"
        },
        {
            "instId": "XAAA-USDT", "instType": "SPOT", "baseCcy": "XAAA", "quoteCcy": "USDT",
            "state": "suspend"
        }
    ]))
}

fn swap_instruments() -> Vec<u8> {
    json_ok(serde_json::json!([
        {
            "instId": "BTC-USDT-SWAP", "instType": "SWAP", "uly": "BTC-USDT",
            "instFamily": "BTC-USDT", "ctType": "linear", "ctVal": "0.01", "ctValCcy": "BTC",
            "settleCcy": "USDT", "state": "live"
        },
        {
            "instId": "BTC-USD-SWAP", "instType": "SWAP", "uly": "BTC-USD",
            "instFamily": "BTC-USD", "ctType": "inverse", "ctVal": "100", "ctValCcy": "USD",
            "settleCcy": "BTC", "state": "live"
        },
        {
            "instId": "BAD-USD-SWAP", "instType": "SWAP", "uly": "BAD-USD",
            "ctType": "unknown", "state": "live"
        }
    ]))
}

fn futures_instruments() -> Vec<u8> {
    json_ok(serde_json::json!([
        {
            "instId": FUTURE_INST_ID, "instType": "FUTURES", "uly": "BTC-USD",
            "instFamily": "BTC-USD_UM", "ctType": "linear", "ctVal": "0.01", "ctValCcy": "BTC",
            "settleCcy": "USD", "expTime": "1806019200000", "state": "live"
        },
        {
            "instId": "BTC-USD-270326", "instType": "FUTURES", "uly": "BTC-USD",
            "instFamily": "BTC-USD", "ctType": "inverse", "ctVal": "100", "ctValCcy": "USD",
            "settleCcy": "BTC", "expTime": "1806019200000", "state": "live"
        },
        {
            "instId": "BTC-USD-250326", "instType": "FUTURES", "uly": "BTC-USD",
            "instFamily": "BTC-USD", "ctType": "inverse", "ctVal": "100", "ctValCcy": "USD",
            "settleCcy": "BTC", "expTime": "1742995200000", "state": "live"
        },
        {
            "instId": "BTC-USD-270326", "instType": "FUTURES", "uly": "BTC-USD",
            "ctType": "inverse", "expTime": "1806019200000", "state": "suspend"
        }
    ]))
}

fn candles(_inst_id: &str, base_volume: &str, base_ccy_volume: &str) -> Vec<u8> {
    json_ok(serde_json::json!([
        [
            T0.to_string(),
            "100",
            "102",
            "99",
            "101",
            base_volume,
            base_ccy_volume,
            "10100",
            "1"
        ],
        [
            (T0 + MINUTE).to_string(),
            "101",
            "103",
            "100",
            "102",
            base_volume,
            base_ccy_volume,
            "10200",
            "0"
        ]
    ]))
}

fn candle_frame(
    inst_id: &str,
    channel: &str,
    base_volume: &str,
    base_ccy_volume: &str,
    confirm: &str,
) -> String {
    serde_json::json!({
        "arg": {"channel": channel, "instId": inst_id},
        "data": [[
            T0.to_string(), "100", "102", "99", "101",
            base_volume, base_ccy_volume, "10100", confirm
        ]]
    })
    .to_string()
}

fn trade_frame(inst_id: &str) -> String {
    serde_json::json!({
        "arg": {"channel": "trades", "instId": inst_id},
        "data": [{
            "instId": inst_id, "tradeId": "t-1", "px": "101.5", "sz": "2",
            "side": "buy", "ts": (T0 + 1_000).to_string()
        }]
    })
    .to_string()
}

fn adapter_at(rest: &str, ws: &str) -> OkxAdapter {
    OkxAdapter::with_endpoints(rest, ws).expect("okx endpoints")
}

fn series(
    symbol: &str,
    market_type: MarketType,
    expiry: Option<Expiry>,
    tf: Timeframe,
) -> SeriesKey {
    SeriesKey::for_market("OKX", market_type, symbol, expiry, tf).expect("series key")
}

#[test]
fn discovery_covers_spot_linear_inverse_swap_and_dated_futures() {
    let (server, requests) = start_http_server(vec![
        ("200 OK".to_owned(), spot_instruments()),
        ("200 OK".to_owned(), swap_instruments()),
        ("200 OK".to_owned(), futures_instruments()),
    ]);
    let adapter = adapter_at(&server.url("http", ""), "ws://127.0.0.1:1");
    let symbols = adapter
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("fetch symbols");
    let listed: Vec<&str> = symbols.iter().map(CanonicalSymbol::symbol).collect();
    assert_eq!(
        listed,
        vec![
            "BTC-USD-270326",
            "BTC-USD-SWAP",
            "BTC-USDT",
            "BTC-USDT-SWAP",
            FUTURE_INST_ID
        ]
    );
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 3);
    for (index, inst_type) in ["SPOT", "SWAP", "FUTURES"].iter().enumerate() {
        assert!(
            recorded[index]
                .target
                .contains(&format!("instType={inst_type}")),
            "{}",
            recorded[index].target
        );
    }
    let find = |name: &str| {
        symbols
            .iter()
            .find(|symbol| symbol.symbol() == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let spot = find("BTC-USDT");
    assert_eq!(spot.market_type(), MarketType::Spot);
    assert_eq!(spot.contract_style(), ContractStyle::Spot);
    assert_eq!(spot.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(spot.contract_size(), None);
    assert_eq!(spot.description(), "BTC / USDT");

    let linear_perp = find("BTC-USDT-SWAP");
    assert_eq!(linear_perp.market_type(), MarketType::Perpetual);
    assert_eq!(linear_perp.expiry(), None);
    assert_eq!(linear_perp.contract_style(), ContractStyle::Linear);
    assert_eq!(linear_perp.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(linear_perp.contract_size(), Some(0.01));
    assert_eq!(linear_perp.base(), "BTC");
    assert_eq!(linear_perp.quote(), "USDT");
    assert!(linear_perp.description().contains("Perpetual"));

    let inverse_perp = find("BTC-USD-SWAP");
    assert_eq!(inverse_perp.market_type(), MarketType::Perpetual);
    assert_eq!(inverse_perp.contract_style(), ContractStyle::Inverse);
    assert_eq!(inverse_perp.contract_size(), None);
    assert_eq!(inverse_perp.base(), "BTC");
    assert_eq!(inverse_perp.quote(), "USD");

    let linear_future = find(FUTURE_INST_ID);
    assert_eq!(linear_future.market_type(), MarketType::Future);
    assert_eq!(
        linear_future.expiry(),
        Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry"))
    );
    assert_eq!(linear_future.contract_style(), ContractStyle::Linear);
    assert_eq!(linear_future.contract_size(), Some(0.01));

    let inverse_future = find("BTC-USD-270326");
    assert_eq!(inverse_future.market_type(), MarketType::Future);
    assert_eq!(
        inverse_future.expiry(),
        Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry"))
    );
    assert_eq!(inverse_future.contract_style(), ContractStyle::Inverse);

    // Discovery contract: every listed instrument round-trips and plans cleanly.
    for symbol in &symbols {
        let mapped = adapter
            .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
            .expect("canonical instrument");
        assert_eq!(mapped.symbol(), symbol.symbol());
        assert_eq!(mapped.market_type(), symbol.market_type());
        assert_eq!(mapped.expiry(), symbol.expiry());
        assert_eq!(mapped.base(), symbol.base());
        assert_eq!(mapped.quote(), symbol.quote());
        assert_eq!(mapped.display_name(), symbol.display_name());
        let m1 = symbol.series_key(Timeframe::M1).expect("m1");
        adapter.validate_series(&m1).expect("validate m1");
        assert!(adapter.history_request(&m1, 3, None).is_ok());
        assert!(adapter.live_subscription(&m1).is_ok());
        let tick = symbol.series_key(Timeframe::Ticks(10)).expect("tick");
        assert!(adapter.trade_subscription(&tick).is_ok());
    }
}

#[test]
fn history_and_ws_use_volccy_on_derivatives_and_vol_on_spot() {
    let cases = [
        ("BTC-USDT", MarketType::Spot, None, "2.5", "9.9"),
        ("BTC-USDT-SWAP", MarketType::Perpetual, None, "1710", "17.1"),
        ("BTC-USD-SWAP", MarketType::Perpetual, None, "15", "0.0308"),
        (
            FUTURE_INST_ID,
            MarketType::Future,
            Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry")),
            "30",
            "0.3",
        ),
        (
            "BTC-USD-270326",
            MarketType::Future,
            Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry")),
            "15",
            "0.0308",
        ),
    ];
    for (inst_id, market_type, expiry, contracts, base_volume) in cases {
        let (server, requests) = start_http_server(vec![(
            "200 OK".to_owned(),
            candles(inst_id, contracts, base_volume),
        )]);
        let adapter = adapter_at(&server.url("http", ""), "ws://127.0.0.1:1");
        let key = series(inst_id, market_type, expiry, Timeframe::M1);
        let request = adapter
            .history_request(&key, 3, None)
            .unwrap_or_else(|error| panic!("{inst_id}: history_request: {error}"));
        assert!(
            request
                .url()
                .to_string()
                .contains(&format!("instId={inst_id}"))
        );
        let history = adapter
            .parse_history(&key, &candles(inst_id, contracts, base_volume))
            .unwrap_or_else(|error| panic!("{inst_id}: parse_history: {error}"));
        assert_eq!(history.len(), 2, "{inst_id}");
        let expected_volume = if market_type == MarketType::Spot {
            contracts.parse::<f64>().expect("volume")
        } else {
            base_volume.parse::<f64>().expect("volume")
        };
        match &history[0] {
            BarUpdate::Closed(found, bar) => {
                assert_eq!(found, &key);
                assert_eq!(bar.time(), T0);
                assert_eq!(bar.volume(), expected_volume, "{inst_id} closed volume");
            }
            other => panic!("{inst_id}: expected closed, got {other:?}"),
        }
        match &history[1] {
            BarUpdate::Forming(found, bar) => {
                assert_eq!(found, &key);
                assert_eq!(bar.time(), T0 + MINUTE);
                assert_eq!(bar.volume(), expected_volume, "{inst_id} forming volume");
            }
            other => panic!("{inst_id}: expected forming, got {other:?}"),
        }

        let subscription = adapter.live_subscription(&key).expect("subscription");
        assert_eq!(
            subscription.ws_url.to_string(),
            "ws://127.0.0.1:1/ws/v5/business"
        );
        assert_eq!(
            subscription.subscribe_messages,
            vec![format!(
                r#"{{"op":"subscribe","args":[{{"channel":"candle1m","instId":"{inst_id}"}}]}}"#
            )]
        );
        let frame = candle_frame(inst_id, "candle1m", contracts, base_volume, "0");
        let updates = adapter
            .handle_ws_message(&key, &frame)
            .unwrap_or_else(|error| panic!("{inst_id}: ws: {error}"));
        assert_eq!(updates.len(), 1, "{inst_id}");
        match &updates[0] {
            BarUpdate::Forming(found, bar) => {
                assert_eq!(found, &key);
                assert_eq!(bar.volume(), expected_volume, "{inst_id} ws volume");
            }
            other => panic!("{inst_id}: expected forming, got {other:?}"),
        }
        let closed_frame = candle_frame(inst_id, "candle1m", contracts, base_volume, "1");
        let updates = adapter
            .handle_ws_message(&key, &closed_frame)
            .expect("ws closed");
        assert!(matches!(&updates[0], BarUpdate::Closed(..)), "{inst_id}");

        // Trade feed uses the right instType for REST history and WS subscriptions.
        let tick = series(inst_id, market_type, expiry, Timeframe::Ticks(10));
        let trade_sub = adapter
            .trade_subscription(&tick)
            .expect("trade subscription");
        assert_eq!(
            trade_sub.ws_url.to_string(),
            "ws://127.0.0.1:1/ws/v5/public"
        );
        assert_eq!(
            trade_sub.subscribe_messages,
            vec![format!(
                r#"{{"op":"subscribe","args":[{{"channel":"trades","instId":"{inst_id}"}}]}}"#
            )]
        );
        let trades = adapter
            .parse_ws_trades(&tick, &trade_frame(inst_id))
            .unwrap_or_else(|error| panic!("{inst_id}: trades: {error}"));
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].quantity(), 2.0);
        let expected_inst_type = match market_type {
            MarketType::Spot => "SPOT",
            MarketType::Perpetual => "SWAP",
            MarketType::Future => "FUTURES",
        };
        let trade_request = adapter
            .trade_history_request(&tick, 10, None)
            .expect("trade history request");
        assert!(
            trade_request.url().to_string().contains(&format!(
                "instType={expected_inst_type}&instId={inst_id}&limit=10"
            )),
            "{}",
            trade_request.url()
        );
        drop(server);
        let _ = requests;
    }
}

#[test]
fn expired_futures_and_cross_market_identity_errors_are_rejected() {
    let (server, _requests) = start_http_server(vec![
        ("200 OK".to_owned(), spot_instruments()),
        ("200 OK".to_owned(), json_ok(serde_json::json!([]))),
        ("200 OK".to_owned(), futures_instruments()),
    ]);
    let adapter = adapter_at(&server.url("http", ""), "ws://127.0.0.1:1");
    let symbols = adapter
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("fetch");
    assert!(
        !symbols
            .iter()
            .any(|symbol| symbol.symbol() == "BTC-USD-250326"),
        "expired future must be excluded from discovery"
    );

    let expired = series(
        "BTC-USD-250326",
        MarketType::Future,
        Some(Expiry::parse("2025-03-26").expect("expiry")),
        Timeframe::M1,
    );
    assert!(adapter.validate_series(&expired).is_err());
    assert!(adapter.validate_live_series(&expired).is_err());
    assert!(adapter.history_request(&expired, 3, None).is_err());
    assert!(adapter.live_subscription(&expired).is_err());
    assert!(
        adapter
            .parse_history(&expired, &candles("BTC-USD-250326", "1", "1"))
            .is_err()
    );
    assert!(
        adapter
            .handle_ws_message(
                &expired,
                &candle_frame("BTC-USD-250326", "candle1m", "1", "1", "0")
            )
            .is_err()
    );
    let expired_tick = series(
        "BTC-USD-250326",
        MarketType::Future,
        Some(Expiry::parse("2025-03-26").expect("expiry")),
        Timeframe::Ticks(10),
    );
    assert!(adapter.trade_subscription(&expired_tick).is_err());

    // Legacy spot keys cannot accidentally select a perpetual or future.
    let legacy_perp = SeriesKey::new("OKX", "BTC-USDT-SWAP", Timeframe::M1).expect("legacy");
    assert!(adapter.validate_series(&legacy_perp).is_err());
    let spot = adapter.canonical_symbol("BTC-USDT").expect("spot");
    assert_eq!(spot.market_type(), MarketType::Spot);
    let perp = adapter
        .canonical_instrument("BTC-USDT-SWAP", MarketType::Perpetual, None)
        .expect("perp");
    assert_eq!(perp.market_type(), MarketType::Perpetual);
    assert!(
        adapter
            .canonical_instrument("BTC-USDT-SWAP", MarketType::Spot, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC-USDT", MarketType::Perpetual, None)
            .is_none()
    );
    let future = adapter
        .canonical_instrument(
            FUTURE_INST_ID,
            MarketType::Future,
            Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry")),
        )
        .expect("future");
    assert_eq!(future.contract_style(), ContractStyle::Linear);
    assert!(
        adapter
            .canonical_instrument(
                FUTURE_INST_ID,
                MarketType::Future,
                Some(Expiry::parse("2027-06-25").expect("expiry")),
            )
            .is_none()
    );
    // Spot, perpetual and dated future produce distinct series keys.
    let k_spot = spot.series_key(Timeframe::M1).expect("spot key");
    let k_perp = perp.series_key(Timeframe::M1).expect("perp key");
    let k_future = future.series_key(Timeframe::M1).expect("future key");
    assert_ne!(k_spot, k_perp);
    assert_ne!(k_perp, k_future);
    assert_ne!(k_spot, k_future);
}

#[test]
fn mock_ws_delivers_derivative_candles_and_trades() {
    let cases = [
        ("BTC-USDT-SWAP", MarketType::Perpetual, None),
        (
            FUTURE_INST_ID,
            MarketType::Future,
            Some(Expiry::parse(FUTURE_EXPIRY).expect("expiry")),
        ),
    ];
    for (inst_id, market_type, expiry) in cases {
        let (server, record) = start_ws_server(
            1,
            vec![candle_frame(inst_id, "candle1m", "1710", "17.1", "0")],
        );
        let (trade_server, trade_record) = start_ws_server(1, vec![trade_frame(inst_id)]);
        let adapter = adapter_at("http://127.0.0.1:1", &server.url("ws", ""));
        let key = series(inst_id, market_type, expiry, Timeframe::M1);
        let subscription = adapter.live_subscription(&key).expect("subscription");
        let cancel = CancelToken::new();
        let mut socket = subscription
            .open(5_000, &cancel)
            .unwrap_or_else(|error| panic!("{inst_id}: ws open: {error}"));
        let text = match socket.read_message().expect("candle read") {
            WsMessage::Text(text) => text,
            other => panic!("{inst_id}: unexpected candle frame: {other:?}"),
        };
        let updates = adapter
            .handle_ws_message(&key, &text)
            .unwrap_or_else(|error| panic!("{inst_id}: ws candle: {error}"));
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].series(), &key);
        match &updates[0] {
            BarUpdate::Forming(_, bar) => assert_eq!(bar.volume(), 17.1),
            other => panic!("{inst_id}: expected forming, got {other:?}"),
        }
        let _ = socket.close();

        let tick = series(inst_id, market_type, expiry, Timeframe::Ticks(10));
        let trade_adapter = adapter_at("http://127.0.0.1:1", &trade_server.url("ws", ""));
        let trade_sub = trade_adapter
            .trade_subscription(&tick)
            .expect("trade subscription");
        let mut socket = trade_sub
            .open(5_000, &cancel)
            .unwrap_or_else(|error| panic!("{inst_id}: trade ws open: {error}"));
        let text = match socket.read_message().expect("trade read") {
            WsMessage::Text(text) => text,
            other => panic!("{inst_id}: unexpected trade frame: {other:?}"),
        };
        let trades = trade_adapter
            .parse_ws_trades(&tick, &text)
            .unwrap_or_else(|error| panic!("{inst_id}: ws trade: {error}"));
        assert_eq!(trades.len(), 1, "{inst_id}");
        let _ = socket.close();
        let trade_record = trade_record.lock().expect("trade record");
        assert_eq!(
            trade_record.subscribe_frames,
            vec![format!(
                r#"{{"op":"subscribe","args":[{{"channel":"trades","instId":"{inst_id}"}}]}}"#
            )]
        );
        drop(trade_record);
        drop(trade_server);

        let record = record.lock().expect("record");
        assert_eq!(record.path, "/ws/v5/business");
        assert_eq!(
            record.subscribe_frames,
            vec![format!(
                r#"{{"op":"subscribe","args":[{{"channel":"candle1m","instId":"{inst_id}"}}]}}"#
            )]
        );
    }
}

/// Opt-in live smoke covering spot, linear/inverse SWAP perpetuals and linear/inverse dated
/// FUTURES. Run with:
///   $env:OCHART_LIVE_SMOKE="1"
///   cargo test -p ochart-adapters --test okx_markets -- --ignored --nocapture
///
/// Prints counts only; no prices, payloads or venue data are written to the repository.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_okx_markets_smoke() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        println!("SKIP live_okx_markets_smoke: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = OkxAdapter::new().expect("okx adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let discovered = adapter
        .fetch_symbols(&client, &cancel)
        .expect("live OKX discovery");
    println!(
        "LIVE OKX discovery: total={} spot={} perp={} future={}",
        discovered.len(),
        discovered
            .iter()
            .filter(|s| s.market_type() == MarketType::Spot)
            .count(),
        discovered
            .iter()
            .filter(|s| s.market_type() == MarketType::Perpetual)
            .count(),
        discovered
            .iter()
            .filter(|s| s.market_type() == MarketType::Future)
            .count()
    );
    assert!(
        discovered
            .iter()
            .any(|s| s.market_type() == MarketType::Future),
        "expected live dated futures"
    );

    let mut cases: Vec<(String, MarketType, Option<Expiry>, &str)> = Vec::new();
    let pick = |preferred: &str, market_type: MarketType, style: ContractStyle| {
        discovered
            .iter()
            .find(|s| {
                s.symbol() == preferred
                    && s.market_type() == market_type
                    && s.contract_style() == style
            })
            .or_else(|| {
                discovered
                    .iter()
                    .find(|s| s.market_type() == market_type && s.contract_style() == style)
            })
            .cloned()
    };
    for (preferred, market_type, style, label) in [
        ("BTC-USDT", MarketType::Spot, ContractStyle::Spot, "spot"),
        (
            "BTC-USDT-SWAP",
            MarketType::Perpetual,
            ContractStyle::Linear,
            "linear-perp",
        ),
        (
            "BTC-USD-SWAP",
            MarketType::Perpetual,
            ContractStyle::Inverse,
            "inverse-perp",
        ),
        (
            "BTC-USD_UM-270129",
            MarketType::Future,
            ContractStyle::Linear,
            "linear-future",
        ),
        (
            "BTC-USD-270129",
            MarketType::Future,
            ContractStyle::Inverse,
            "inverse-future",
        ),
    ] {
        if let Some(symbol) = pick(preferred, market_type, style) {
            cases.push((
                symbol.symbol().to_owned(),
                market_type,
                symbol.expiry(),
                label,
            ));
        } else {
            println!("LIVE OKX SKIP {label}: no live instrument available");
        }
    }
    assert!(
        cases.iter().any(|case| case.1 == MarketType::Spot)
            && cases.iter().any(|case| case.1 == MarketType::Perpetual)
            && cases.iter().any(|case| case.1 == MarketType::Future),
        "expected spot, perpetual and dated future cases"
    );

    // Expired futures must be rejected even against the live catalog.
    let expired = series(
        "BTC-USD-250326",
        MarketType::Future,
        Some(Expiry::parse("2025-03-26").expect("expiry")),
        Timeframe::M1,
    );
    assert!(adapter.validate_live_series(&expired).is_err());

    for (inst_id, market_type, expiry, label) in &cases {
        let canonical = adapter
            .canonical_instrument(inst_id, *market_type, *expiry)
            .unwrap_or_else(|| panic!("{label}: canonical_instrument failed"));
        assert_eq!(canonical.symbol(), inst_id);
        assert_eq!(canonical.market_type(), *market_type);
        assert_eq!(canonical.expiry(), *expiry);
        let m1 = series(inst_id, *market_type, *expiry, Timeframe::M1);

        let history = adapter
            .fetch_history(&client, &m1, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{label} {inst_id}: history failed: {error}"));
        let closed = history
            .iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(_, bar) => Some(*bar),
                BarUpdate::Forming(..) => None,
            })
            .count();
        let forming = history.iter().filter(|update| update.is_forming()).count();
        assert!(closed > 0, "{label} {inst_id}: no closed bars");
        for update in &history {
            assert_eq!(update.series(), &m1);
            match update {
                BarUpdate::Closed(_, bar) => {
                    assert_eq!(Timeframe::M1.bucket_start(bar.time()), Some(bar.time()));
                }
                BarUpdate::Forming(_, bar) => {
                    assert_eq!(Timeframe::M1.bucket_start(bar.time()), Some(bar.time()));
                }
            }
        }

        let tick = series(inst_id, *market_type, *expiry, Timeframe::Ticks(10));
        let trades: Vec<Trade> = adapter
            .fetch_trade_history(&client, &tick, 5, None, &cancel)
            .unwrap_or_else(|error| panic!("{label} {inst_id}: trade history failed: {error}"));
        assert!(!trades.is_empty(), "{label} {inst_id}: no REST trades");

        let candle_sub = adapter
            .live_subscription(&m1)
            .unwrap_or_else(|error| panic!("{label} {inst_id}: live subscription failed: {error}"));
        let (ws_messages, ws_updates) = smoke_ws_candles(&adapter, &m1, &candle_sub);
        assert!(
            ws_updates > 0,
            "{label} {inst_id}: no WS candle updates after {ws_messages} messages"
        );

        let trade_sub = adapter.trade_subscription(&tick).unwrap_or_else(|error| {
            panic!("{label} {inst_id}: trade subscription failed: {error}")
        });
        let (trade_messages, ws_trades) = smoke_ws_trades(&adapter, &tick, &trade_sub);
        if ws_trades == 0 {
            // Far-dated or thin futures may have no print during the bounded smoke window;
            // candle updates and REST trades still prove the instrument identity end to end.
            assert_eq!(
                *market_type,
                MarketType::Future,
                "{label} {inst_id}: no WS trades after {trade_messages} messages"
            );
            println!("LIVE OKX NOTE {label} {inst_id}: no WS trade print during smoke window");
        }
        println!(
            "LIVE OKX OK {label} {inst_id}: REST closed={closed} forming={forming} trades={} | WS messages={ws_messages} updates={ws_updates} trade_messages={trade_messages} trades={ws_trades}",
            trades.len()
        );
    }
}

fn smoke_ws_candles(
    adapter: &dyn VenueAdapter,
    series: &SeriesKey,
    subscription: &ochart_adapters::LiveSubscription,
) -> (usize, usize) {
    let cancel = CancelToken::new();
    let cancel_guard = cancel.clone();
    let watchdog = std::thread::spawn(move || {
        for _ in 0..120 {
            if cancel_guard.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_guard.cancel();
    });
    let mut socket = subscription
        .open(12_000, &cancel)
        .unwrap_or_else(|error| panic!("{}: WS connect failed: {error}", series));
    let mut messages = 0usize;
    let mut updates = 0usize;
    while messages < 12 && updates == 0 {
        match socket.read_message() {
            Ok(WsMessage::Text(text)) => {
                messages += 1;
                let list = adapter
                    .handle_ws_message(series, &text)
                    .unwrap_or_else(|error| panic!("{}: WS parse failed: {error}", series));
                for update in &list {
                    assert_eq!(update.series(), series);
                }
                updates += list.len();
            }
            Ok(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)) => messages += 1,
            Ok(WsMessage::Close { .. }) | Err(_) => break,
        }
    }
    cancel.cancel();
    let _ = watchdog.join();
    let _ = socket.close();
    (messages, updates)
}

fn smoke_ws_trades(
    adapter: &dyn VenueAdapter,
    series: &SeriesKey,
    subscription: &ochart_adapters::LiveSubscription,
) -> (usize, usize) {
    let cancel = CancelToken::new();
    let cancel_guard = cancel.clone();
    let watchdog = std::thread::spawn(move || {
        for _ in 0..150 {
            if cancel_guard.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_guard.cancel();
    });
    let mut socket = subscription
        .open(12_000, &cancel)
        .unwrap_or_else(|error| panic!("{}: trade WS connect failed: {error}", series));
    let mut messages = 0usize;
    let mut trades = 0usize;
    let mut last_issue: Option<String> = None;
    while messages < 30 && trades == 0 {
        match socket.read_message() {
            Ok(WsMessage::Text(text)) => {
                messages += 1;
                match adapter.parse_ws_trades(series, &text) {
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
    cancel.cancel();
    let _ = watchdog.join();
    let _ = socket.close();
    if trades == 0 {
        println!("WS TRADE DIAG {series}: messages={messages} issue={last_issue:?}");
    }
    (messages, trades)
}
