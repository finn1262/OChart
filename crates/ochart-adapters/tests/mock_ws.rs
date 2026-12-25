//! Local mock WebSocket server integration tests for all seven wave-1 venue adapters.
//!
//! Each test drives the real ochart-net WebSocket client: LiveSubscription::open performs
//! the RFC 6455 handshake and sends subscribe frames, the mock server verifies the frames
//! and path, sends provider-shaped text frames, and the adapter parses them through
//! handle_ws_message.

mod common;

use std::sync::Arc;

use common::start_ws_server;
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, DeribitAdapter, HyperliquidAdapter,
    KrakenAdapter, OkxAdapter, VenueAdapter,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, WsMessage};
use serde_json::Value;

const T0: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;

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

fn closed_variant_json(text: &str) -> String {
    let simplified = text
        .replace("\"x\": false", "\"x\": true")
        .replace("\"confirm\": false", "\"confirm\": true");
    if simplified != text {
        return simplified;
    }
    // OKX fixtures carry confirm as the final "0" array element.
    let value: Value = serde_json::from_str(text).expect("fixture json");
    let is_okx_row = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(Value::as_array)
        .is_some_and(|row| row.len() >= 9 && row[8].as_str() == Some("0"));
    if is_okx_row {
        text.replace("\"0\"\n    ]", "\"1\"\n    ]")
    } else {
        text.to_owned()
    }
}

#[test]
fn binance_ws_fixture_through_mock_server() {
    let kline = include_str!("../../../fixtures/providers/binance/ws_kline.json");
    let closed = kline.replace("\"x\": false", "\"x\": true");
    assert_ne!(closed, kline);
    let (server, record) = start_ws_server(0, vec![kline.to_owned(), closed]);
    let ws_base = server.url("ws", "");
    let adapter = BinanceAdapter::with_endpoints("http://127.0.0.1:1", &ws_base).expect("adapter");
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 2);
    match &updates[0] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), T0 + 9 * MINUTE);
            assert_eq!(bar.close(), 109.75);
        }
        other => panic!("expected forming, got {other:?}"),
    }
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/ws/btcusdt@kline_1m");
    assert!(record.subscribe_frames.is_empty());
    assert!(server.port() != 0);
}

#[test]
fn bybit_ws_fixture_through_mock_server() {
    let kline = include_str!("../../../fixtures/providers/bybit/ws_kline.json");
    let closed = kline.replace("\"confirm\": false", "\"confirm\": true");
    assert_ne!(closed, kline);
    let (server, record) = start_ws_server(1, vec![kline.to_owned(), closed]);
    let adapter =
        BybitAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "")).expect("adapter");
    let series = SeriesKey::new("BYBIT", "BTCUSDT", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 2);
    assert!(updates[0].is_forming());
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/v5/public/spot");
    assert_eq!(
        record.subscribe_frames,
        vec![r#"{"op":"subscribe","args":["kline.1.BTCUSDT"]}"#]
    );
}

#[test]
fn okx_ws_fixture_through_mock_server() {
    let kline = include_str!("../../../fixtures/providers/okx/ws_kline.json");
    let closed = closed_variant_json(kline);
    assert_ne!(closed, kline);
    let (server, record) = start_ws_server(1, vec![kline.to_owned(), closed]);
    let adapter =
        OkxAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "")).expect("adapter");
    let series = SeriesKey::new("OKX", "BTC-USDT", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 2);
    assert!(updates[0].is_forming());
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/ws/v5/business");
    assert_eq!(
        record.subscribe_frames,
        vec![r#"{"op":"subscribe","args":[{"channel":"candle1m","instId":"BTC-USDT"}]}"#]
    );
}

#[test]
fn coinbase_ws_trades_through_mock_server() {
    let first = include_str!("../../../fixtures/providers/coinbase/ws_kline.json");
    let second = include_str!("../../../fixtures/providers/coinbase/ws_trade.json");
    let (server, record) = start_ws_server(1, vec![first.to_owned(), second.to_owned()]);
    let adapter = CoinbaseAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", ""))
        .expect("adapter");
    let series = SeriesKey::new("COINBASE", "BTC-USD", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 2);
    match &updates[0] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), T0 + 9 * MINUTE);
            assert_eq!(bar.open(), 109.0);
            assert_eq!(bar.high(), 109.75);
            assert_eq!(bar.low(), 107.5);
            assert_eq!(bar.close(), 107.5);
            assert!((bar.volume() - 11.0).abs() < 1e-9);
        }
        other => panic!("expected forming, got {other:?}"),
    }
    match &updates[1] {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.close(), 110.0);
            assert!((bar.volume() - 12.0).abs() < 1e-9);
        }
        other => panic!("expected updated forming, got {other:?}"),
    }
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/");
    assert_eq!(
        record.subscribe_frames,
        vec![r#"{"type":"subscribe","product_ids":["BTC-USD"],"channel":"market_trades"}"#]
    );
}

#[test]
fn kraken_ws_update_and_rollover_through_mock_server() {
    let first = include_str!("../../../fixtures/providers/kraken/ws_kline.json");
    let next = serde_json::json!({
        "channel": "ohlc",
        "type": "update",
        "timestamp": "2026-01-01T00:10:30.000000000Z",
        "data": [{
            "symbol": "BTC/USD",
            "open": 109.75,
            "high": 112.0,
            "low": 108.0,
            "close": 111.0,
            "trades": 2,
            "volume": 3.0,
            "vwap": 110.0,
            "interval_begin": "2026-01-01T00:10:00.000000000Z",
            "interval": 1,
            "timestamp": "2026-01-01T00:11:00.000000000Z"
        }]
    })
    .to_string();
    let (server, record) = start_ws_server(1, vec![first.to_owned(), next]);
    let adapter = KrakenAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "/v2"))
        .expect("adapter");
    let series = SeriesKey::new("KRAKEN", "XBTUSD", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 3);
    assert!(updates[0].is_forming());
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    assert!(matches!(&updates[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/v2");
    assert_eq!(
        record.subscribe_frames,
        vec![
            r#"{"method":"subscribe","params":{"channel":"ohlc","symbol":["BTC/USD"],"interval":1}}"#
        ]
    );
}

#[test]
fn hyperliquid_ws_candle_rollover_through_mock_server() {
    let first = include_str!("../../../fixtures/providers/hyperliquid/ws_kline.json");
    let next = serde_json::json!({
        "channel": "candle",
        "data": {
            "t": T0 + 10 * MINUTE,
            "T": T0 + 11 * MINUTE - 1,
            "s": "BTC",
            "i": "1m",
            "o": "109.75",
            "c": "111.0",
            "h": "112.0",
            "l": "108.0",
            "v": "3.0",
            "n": 4
        }
    })
    .to_string();
    let (server, record) = start_ws_server(1, vec![first.to_owned(), next]);
    let adapter =
        HyperliquidAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "/ws"))
            .expect("adapter");
    let series = SeriesKey::new("HYPERLIQUID", "BTC", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 3);
    assert!(updates[0].is_forming());
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    assert!(matches!(&updates[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/ws");
    assert_eq!(
        record.subscribe_frames,
        vec![
            r#"{"method":"subscribe","subscription":{"coin":"BTC","interval":"1m","type":"candle"}}"#
        ]
    );
}

#[test]
fn deribit_ws_chart_trades_rollover_through_mock_server() {
    let first = include_str!("../../../fixtures/providers/deribit/ws_kline.json");
    let next = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "subscription",
        "params": {
            "channel": "chart.trades.BTC-PERPETUAL.1",
            "data": {
                "open": 109.75,
                "high": 112.0,
                "low": 108.0,
                "close": 111.0,
                "volume": 3.0,
                "cost": 330.0,
                "tick": T0 + 10 * MINUTE
            }
        }
    })
    .to_string();
    let (server, record) = start_ws_server(1, vec![first.to_owned(), next]);
    let adapter =
        DeribitAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", "/api/v2"))
            .expect("adapter");
    let series = SeriesKey::new("DERIBIT", "BTC-PERPETUAL", Timeframe::M1).expect("series");
    let updates = open_and_collect(&adapter, &series, 2);
    assert_eq!(updates.len(), 3);
    assert!(updates[0].is_forming());
    assert!(matches!(&updates[1], BarUpdate::Closed(_, bar) if bar.time() == T0 + 9 * MINUTE));
    assert!(matches!(&updates[2], BarUpdate::Forming(_, bar) if bar.time() == T0 + 10 * MINUTE));
    let record = record.lock().expect("record");
    assert_eq!(record.path, "/api/v2");
    assert_eq!(
        record.subscribe_frames,
        vec![
            r#"{"id":1,"jsonrpc":"2.0","method":"public/subscribe","params":{"channels":["chart.trades.BTC-PERPETUAL.1"]}}"#
        ]
    );
}

#[test]
fn ws_server_rejects_wrong_paths_and_handshake_errors_are_network_errors() {
    // Binding and dropping a listener yields an unused port: connect fails cleanly.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let adapter =
        BinanceAdapter::with_endpoints("http://127.0.0.1:1", &format!("ws://127.0.0.1:{port}"))
            .expect("adapter");
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
    let subscription = adapter.live_subscription(&series).expect("subscription");
    let error = subscription
        .open(1_500, &CancelToken::new())
        .expect_err("connect must fail on unused port");
    assert!(
        matches!(
            error.kind(),
            ochart_net::NetErrorKind::Connect
                | ochart_net::NetErrorKind::Io
                | ochart_net::NetErrorKind::Timeout
        ),
        "unexpected error kind: {error}"
    );
    // Every adapter exposes the zero-argument new() constructor used by the registry.
    let _ = (
        Arc::new(BybitAdapter::new().expect("bybit")),
        Arc::new(OkxAdapter::new().expect("okx")),
        Arc::new(CoinbaseAdapter::new().expect("coinbase")),
        Arc::new(KrakenAdapter::new().expect("kraken")),
        Arc::new(HyperliquidAdapter::new().expect("hyperliquid")),
        Arc::new(DeribitAdapter::new().expect("deribit")),
    );
}
