//! Local mock HTTP tests for trade-history feeds used to seed and page tick bars.
//!
//! Every test binds an ephemeral loopback port and drives the real ochart-net HttpClient
//! through VenueAdapter::fetch_trade_history. Fixtures are synthetic provider-shaped payloads.

mod common;

use std::sync::Arc;

use common::start_http_server;
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, DeribitAdapter, HyperliquidAdapter,
    KrakenAdapter, OkxAdapter, TradeHistorySupport, VenueAdapter,
};
use ochart_core::{SeriesKey, Timeframe, TradeSide};
use ochart_net::{CancelToken, HttpClient};

const T0: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;

struct TradeCase {
    id: &'static str,
    venue: &'static str,
    symbol: &'static str,
    fixture: &'static str,
    path: &'static str,
    query_parts: &'static [&'static str],
    ids: [&'static str; 4],
}

const CASES: &[TradeCase] = &[
    TradeCase {
        id: "binance",
        venue: "BINANCE",
        symbol: "BTCUSDT",
        fixture: include_str!("../../../fixtures/providers/binance/trade_history.json"),
        path: "/api/v3/aggTrades",
        query_parts: &["symbol=BTCUSDT", "limit=4"],
        ids: ["a:1", "a:2", "a:3", "a:4"],
    },
    TradeCase {
        id: "bybit",
        venue: "BYBIT",
        symbol: "BTCUSDT",
        fixture: include_str!("../../../fixtures/providers/bybit/trade_history.json"),
        path: "/v5/market/recent-trade",
        query_parts: &["category=spot", "symbol=BTCUSDT", "limit=4"],
        ids: ["trade-1", "trade-2", "trade-3", "trade-4"],
    },
    TradeCase {
        id: "okx",
        venue: "OKX",
        symbol: "BTC-USDT",
        fixture: include_str!("../../../fixtures/providers/okx/trade_history.json"),
        path: "/api/v5/market/trades",
        query_parts: &["instType=SPOT", "instId=BTC-USDT", "limit=4"],
        ids: ["1", "2", "3", "4"],
    },
    TradeCase {
        id: "coinbase",
        venue: "COINBASE",
        symbol: "BTC-USD",
        fixture: include_str!("../../../fixtures/providers/coinbase/trade_history.json"),
        path: "/api/v3/brokerage/market/products/BTC-USD/ticker",
        query_parts: &["limit=4"],
        ids: ["1", "2", "3", "4"],
    },
    TradeCase {
        id: "kraken",
        venue: "KRAKEN",
        symbol: "XBTUSD",
        fixture: include_str!("../../../fixtures/providers/kraken/trade_history.json"),
        path: "/0/public/Trades",
        query_parts: &["pair=XBTUSD", "count=4"],
        ids: ["1", "2", "3", "4"],
    },
    TradeCase {
        id: "deribit",
        venue: "DERIBIT",
        symbol: "BTC-PERPETUAL",
        fixture: include_str!("../../../fixtures/providers/deribit/trade_history.json"),
        path: "/api/v2/public/get_last_trades_by_instrument",
        query_parts: &["instrument_name=BTC-PERPETUAL", "count=4"],
        ids: ["BTC-1", "BTC-2", "BTC-3", "BTC-4"],
    },
];

fn adapter_with_rest(id: &str, rest: &str) -> Arc<dyn VenueAdapter> {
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
        other => panic!("unknown venue {other}"),
    }
}

#[test]
fn mock_trade_history_fetch_sorts_dedupes_and_checks_requests_for_all_history_venues() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for case in CASES {
        let (server, requests) = start_http_server(vec![(
            "200 OK".to_owned(),
            case.fixture.as_bytes().to_vec(),
        )]);
        let rest = server.url("http", "");
        let adapter = adapter_with_rest(case.id, &rest);
        let series = SeriesKey::new(case.venue, case.symbol, Timeframe::Ticks(10)).expect("series");
        adapter
            .validate_series(&series)
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        let trades = adapter
            .fetch_trade_history(&client, &series, 4, None, &cancel)
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        assert_eq!(trades.len(), 4, "{}", case.id);
        let times: Vec<i64> = trades.iter().map(|trade| trade.time()).collect();
        assert_eq!(
            times,
            vec![
                T0 + 9 * MINUTE + 1_000,
                T0 + 9 * MINUTE + 2_000,
                T0 + 9 * MINUTE + 3_000,
                T0 + 9 * MINUTE + 4_000
            ],
            "{}",
            case.id
        );
        let prices: Vec<f64> = trades.iter().map(|trade| trade.price()).collect();
        assert_eq!(prices, vec![109.0, 110.0, 108.5, 109.75], "{}", case.id);
        let sizes: Vec<f64> = trades.iter().map(|trade| trade.quantity()).collect();
        assert_eq!(sizes, vec![1.0, 0.5, 2.0, 0.25], "{}", case.id);
        let sides: Vec<Option<TradeSide>> = trades.iter().map(|trade| trade.side()).collect();
        assert_eq!(
            sides,
            vec![
                Some(TradeSide::Buy),
                Some(TradeSide::Sell),
                Some(TradeSide::Buy),
                Some(TradeSide::Sell)
            ],
            "{}",
            case.id
        );
        let ids: Vec<&str> = trades
            .iter()
            .map(|trade| trade.id().expect("trade id"))
            .collect();
        assert_eq!(ids, case.ids.to_vec(), "{}", case.id);

        let recorded = requests.lock().expect("requests");
        assert_eq!(recorded.len(), 1, "{}", case.id);
        let request = &recorded[0];
        assert_eq!(request.method, "GET", "{}", case.id);
        assert_eq!(request.path(), case.path, "{}", case.id);
        for part in case.query_parts {
            assert!(
                request.query().contains(part),
                "{}: query '{}' missing '{}'",
                case.id,
                request.query(),
                part
            );
        }
    }
}

#[test]
fn mock_trade_history_enforces_limit_cursor_and_stream_only_honesty() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    // limit keeps the newest trades at or before the cutoff, still sorted ascending.
    let case = &CASES[0];
    let (server, requests) = start_http_server(vec![(
        "200 OK".to_owned(),
        case.fixture.as_bytes().to_vec(),
    )]);
    let adapter = adapter_with_rest("binance", &server.url("http", ""));
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::Ticks(10)).expect("series");
    let trades = adapter
        .fetch_trade_history(&client, &series, 2, None, &cancel)
        .expect("limit 2");
    assert_eq!(trades.len(), 2);
    assert_eq!(trades[0].id(), Some("a:3"));
    assert_eq!(trades[1].id(), Some("a:4"));
    assert!(
        adapter
            .fetch_trade_history(&client, &series, 1_001, None, &cancel)
            .is_err()
    );
    assert!(
        adapter
            .fetch_trade_history(&client, &series, 0, None, &cancel)
            .is_err()
    );
    assert!(
        adapter
            .fetch_trade_history(&client, &series, 4, None, &cancel)
            .expect("end cursor")
            .len()
            == 4
    );
    {
        let recorded = requests.lock().expect("requests");
        assert_eq!(
            recorded.len(),
            2,
            "over-limit and zero-limit requests never hit the network"
        );
    }

    // Deribit accepts an end_timestamp cursor and the generic fetch filters locally.
    let case = CASES
        .iter()
        .find(|case| case.id == "deribit")
        .expect("deribit case");
    let (server, requests) = start_http_server(vec![(
        "200 OK".to_owned(),
        case.fixture.as_bytes().to_vec(),
    )]);
    let adapter = adapter_with_rest("deribit", &server.url("http", ""));
    let series = SeriesKey::new("DERIBIT", "BTC-PERPETUAL", Timeframe::Ticks(10)).expect("series");
    let cutoff = T0 + 9 * MINUTE + 2_000;
    let trades = adapter
        .fetch_trade_history(&client, &series, 4, Some(cutoff), &cancel)
        .expect("deribit cursor");
    assert_eq!(trades.len(), 2);
    assert_eq!(trades[0].id(), Some("BTC-1"));
    assert_eq!(trades[1].id(), Some("BTC-2"));
    {
        let recorded = requests.lock().expect("requests");
        assert_eq!(recorded.len(), 1);
        assert!(
            recorded[0].query().contains("end_timestamp=1767226142000"),
            "{}",
            recorded[0].query()
        );
    }

    // Recent-only venues refuse an older-history cursor.
    let case = CASES
        .iter()
        .find(|case| case.id == "bybit")
        .expect("bybit case");
    let (server, _) = start_http_server(vec![(
        "200 OK".to_owned(),
        case.fixture.as_bytes().to_vec(),
    )]);
    let adapter = adapter_with_rest("bybit", &server.url("http", ""));
    let series = SeriesKey::new("BYBIT", "BTCUSDT", Timeframe::Ticks(10)).expect("series");
    let error = adapter
        .fetch_trade_history(&client, &series, 4, Some(cutoff), &cancel)
        .expect_err("bybit has no cursor");
    assert!(
        error.message().contains("does not support paging"),
        "{}",
        error.message()
    );

    // Hyperliquid is stream-only: tick series validate but history is honestly unavailable.
    let hyper = HyperliquidAdapter::new().expect("hyperliquid");
    assert_eq!(
        hyper.descriptor().trade_history(),
        TradeHistorySupport::StreamOnly
    );
    let series = SeriesKey::new("HYPERLIQUID", "BTC", Timeframe::Ticks(10)).expect("series");
    hyper
        .validate_series(&series)
        .expect("tick series validates");
    let error = hyper
        .fetch_trade_history(&client, &series, 10, None, &cancel)
        .expect_err("stream only");
    assert!(
        error.message().contains("trade history is not available")
            && error.message().contains("no trade-history endpoint"),
        "{}",
        error.message()
    );

    // Trade history is a tick-only feed; candle timeframes are rejected clearly.
    let (server, _) = start_http_server(vec![("200 OK".to_owned(), b"[]".to_vec())]);
    let adapter = adapter_with_rest("binance", &server.url("http", ""));
    let candle = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");
    let error = adapter
        .fetch_trade_history(&client, &candle, 4, None, &cancel)
        .expect_err("candle timeframe");
    assert!(
        error.message().contains("tick timeframes"),
        "{}",
        error.message()
    );

    // Non-2xx responses surface as errors.
    let (server, _) = start_http_server(vec![(
        "500 Internal Server Error".to_owned(),
        b"boom".to_vec(),
    )]);
    let adapter = adapter_with_rest("binance", &server.url("http", ""));
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::Ticks(10)).expect("series");
    let error = adapter
        .fetch_trade_history(&client, &series, 4, None, &cancel)
        .expect_err("http 500");
    assert!(
        error.message().contains("HTTP status 500"),
        "{}",
        error.message()
    );
}
