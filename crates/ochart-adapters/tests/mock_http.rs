//! Local mock HTTP server integration tests for all seven wave-1 venue adapters.
//!
//! Every test binds an ephemeral loopback port and drives the real ochart-net HttpClient
//! through VenueAdapter::fetch_history. No real venue data or internet access is used.

mod common;

use std::sync::Arc;

use common::{TestServer, read_http_request, start_http_server};
use ochart_adapters::{
    BinanceAdapter, BybitAdapter, CoinbaseAdapter, DeribitAdapter, HyperliquidAdapter,
    KrakenAdapter, OkxAdapter, VenueAdapter, adapter_for_venue,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, HttpClient, HttpMethod};
use serde_json::Value;

const T0: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;
const AS_OF: i64 = T0 + 9 * MINUTE + 30_000;

struct Case {
    id: &'static str,
    venue: &'static str,
    symbol: &'static str,
    fixture: &'static str,
    path: &'static str,
    query_parts: &'static [&'static str],
    post: bool,
    paginates: bool,
}

const CASES: &[Case] = &[
    Case {
        id: "binance",
        venue: "BINANCE",
        symbol: "BTCUSDT",
        fixture: include_str!("../../../fixtures/providers/binance/history.json"),
        path: "/api/v3/klines",
        query_parts: &[
            "symbol=BTCUSDT",
            "interval=1m",
            "limit=6",
            "endTime=1767226170000",
        ],
        post: false,
        paginates: true,
    },
    Case {
        id: "bybit",
        venue: "BYBIT",
        symbol: "BTCUSDT",
        fixture: include_str!("../../../fixtures/providers/bybit/history.json"),
        path: "/v5/market/kline",
        query_parts: &[
            "category=spot",
            "symbol=BTCUSDT",
            "interval=1",
            "limit=6",
            "end=1767226170000",
        ],
        post: false,
        paginates: true,
    },
    Case {
        id: "okx",
        venue: "OKX",
        symbol: "BTC-USDT",
        fixture: include_str!("../../../fixtures/providers/okx/history.json"),
        path: "/api/v5/market/history-candles",
        query_parts: &[
            "instId=BTC-USDT",
            "bar=1m",
            "limit=6",
            "after=1767226170000",
        ],
        post: false,
        paginates: true,
    },
    Case {
        id: "coinbase",
        venue: "COINBASE",
        symbol: "BTC-USD",
        fixture: include_str!("../../../fixtures/providers/coinbase/history.json"),
        path: "/api/v3/brokerage/market/products/BTC-USD/candles",
        query_parts: &[
            "granularity=ONE_MINUTE",
            "limit=6",
            "start=1767225870",
            "end=1767226170",
        ],
        post: false,
        paginates: true,
    },
    Case {
        id: "kraken",
        venue: "KRAKEN",
        symbol: "XBTUSD",
        fixture: include_str!("../../../fixtures/providers/kraken/history.json"),
        path: "/0/public/OHLC",
        query_parts: &["pair=XBTUSD", "interval=1"],
        post: false,
        paginates: false,
    },
    Case {
        id: "hyperliquid",
        venue: "HYPERLIQUID",
        symbol: "BTC",
        fixture: include_str!("../../../fixtures/providers/hyperliquid/history.json"),
        path: "/info",
        query_parts: &[],
        post: true,
        paginates: true,
    },
    Case {
        id: "deribit",
        venue: "DERIBIT",
        symbol: "BTC-PERPETUAL",
        fixture: include_str!("../../../fixtures/providers/deribit/history.json"),
        path: "/api/v2/public/get_tradingview_chart_data",
        query_parts: &[
            "instrument_name=BTC-PERPETUAL",
            "resolution=1",
            "start_timestamp=1767225840000",
            "end_timestamp=1767226170000",
        ],
        post: false,
        paginates: true,
    },
];

fn adapter_with_endpoints(id: &str, rest: &str, ws: &str) -> Arc<dyn VenueAdapter> {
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

fn series_for(case: &Case, timeframe: Timeframe) -> SeriesKey {
    SeriesKey::new(case.venue, case.symbol, timeframe).expect("series key")
}

fn assert_approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

fn closed_bars(updates: &[BarUpdate]) -> Vec<(i64, f64, f64, f64, f64, f64)> {
    updates
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some((
                bar.time(),
                bar.open(),
                bar.high(),
                bar.low(),
                bar.close(),
                bar.volume(),
            )),
            BarUpdate::Forming(..) => None,
        })
        .collect()
}

fn shift_fixture(id: &str, delta_ms: i64) -> Vec<u8> {
    let text = match id {
        "binance" => CASES[0].fixture,
        "bybit" => CASES[1].fixture,
        "okx" => CASES[2].fixture,
        "coinbase" => CASES[3].fixture,
        "kraken" => CASES[4].fixture,
        "hyperliquid" => CASES[5].fixture,
        "deribit" => CASES[6].fixture,
        other => panic!("unknown fixture {other}"),
    };
    let mut value: Value = serde_json::from_str(text).expect("fixture json");
    match id {
        "binance" => {
            for row in value.as_array_mut().expect("rows") {
                let row = row.as_array_mut().expect("row");
                for index in [0usize, 6] {
                    let shifted = row[index].as_i64().expect("ms") + delta_ms;
                    row[index] = Value::from(shifted);
                }
            }
        }
        "bybit" => {
            for row in value["result"]["list"].as_array_mut().expect("list") {
                let row = row.as_array_mut().expect("row");
                let shifted = row[0].as_str().expect("ms").parse::<i64>().expect("i64") + delta_ms;
                row[0] = Value::from(shifted.to_string());
            }
        }
        "okx" => {
            for row in value["data"].as_array_mut().expect("data") {
                let row = row.as_array_mut().expect("row");
                let shifted = row[0].as_str().expect("ms").parse::<i64>().expect("i64") + delta_ms;
                row[0] = Value::from(shifted.to_string());
            }
        }
        "coinbase" => {
            for candle in value["candles"].as_array_mut().expect("candles") {
                let shifted = candle["start"]
                    .as_str()
                    .expect("secs")
                    .parse::<i64>()
                    .expect("i64")
                    + delta_ms / 1_000;
                candle["start"] = Value::from(shifted.to_string());
            }
        }
        "kraken" => {
            let seconds = delta_ms / 1_000;
            for row in value["result"]["XXBTZUSD"].as_array_mut().expect("rows") {
                let row = row.as_array_mut().expect("row");
                row[0] = Value::from(row[0].as_i64().expect("secs") + seconds);
            }
            value["result"]["last"] =
                Value::from(value["result"]["last"].as_i64().expect("last") + seconds);
        }
        "hyperliquid" => {
            for candle in value.as_array_mut().expect("candles") {
                candle["t"] = Value::from(candle["t"].as_i64().expect("t") + delta_ms);
                candle["T"] = Value::from(candle["T"].as_i64().expect("T") + delta_ms);
            }
        }
        "deribit" => {
            for tick in value["result"]["ticks"].as_array_mut().expect("ticks") {
                let shifted = tick.as_i64().expect("tick") + delta_ms;
                *tick = Value::from(shifted);
            }
        }
        _ => unreachable!(),
    }
    serde_json::to_vec(&value).expect("json")
}

#[test]
fn fixture_history_fetch_through_mock_http_for_all_wave1_venues() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for case in CASES {
        let (server, requests) = start_http_server(vec![(
            "200 OK".to_owned(),
            case.fixture.as_bytes().to_vec(),
        )]);
        let rest = server.url("http", "");
        let adapter = adapter_with_endpoints(case.id, &rest, "ws://127.0.0.1:1");
        let series = series_for(case, Timeframe::M1);
        let updates = adapter
            .fetch_history(&client, &series, 5, Some(AS_OF), &cancel)
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        // limit counts closed bars; the forming bar for the as-of bucket is additional.
        assert_eq!(updates.len(), 6, "{}", case.id);
        for update in &updates[..5] {
            match update {
                BarUpdate::Closed(found, _) => assert_eq!(found, &series, "{}", case.id),
                other => panic!("{}: expected closed, got {other:?}", case.id),
            }
        }
        assert!(updates[5].is_forming(), "{}", case.id);
        let closed = closed_bars(&updates);
        assert_eq!(
            closed.iter().map(|bar| bar.0).collect::<Vec<_>>(),
            vec![
                T0 + 4 * MINUTE,
                T0 + 5 * MINUTE,
                T0 + 6 * MINUTE,
                T0 + 7 * MINUTE,
                T0 + 8 * MINUTE
            ],
            "{}",
            case.id
        );
        assert_eq!(closed.len(), 5, "{}", case.id);
        let last = closed[4];
        assert_approx(last.1, 108.0);
        assert_approx(last.2, 110.5);
        assert_approx(last.3, 106.5);
        assert_approx(last.4, 108.75);
        assert_approx(last.5, 18.0);
        match &updates[5] {
            BarUpdate::Forming(found, bar) => {
                assert_eq!(found, &series, "{}", case.id);
                assert_eq!(bar.time(), T0 + 9 * MINUTE, "{}", case.id);
                assert_approx(bar.open(), 109.0);
                assert_approx(bar.high(), 111.5);
                assert_approx(bar.low(), 107.5);
                assert_approx(bar.close(), 109.75);
                assert_approx(bar.volume(), 19.0);
            }
            other => panic!("{}: expected forming, got {other:?}", case.id),
        }

        let recorded = requests.lock().expect("requests");
        assert_eq!(recorded.len(), 1, "{}", case.id);
        let request = &recorded[0];
        if case.post {
            assert_eq!(request.method, "POST", "{}", case.id);
        } else {
            assert_eq!(request.method, "GET", "{}", case.id);
        }
        assert_eq!(request.path(), case.path, "{}", case.id);
        assert_eq!(
            request.header("connection"),
            Some("keep-alive"),
            "{}: ochart-net sends HTTP/1.1 keep-alive requests",
            case.id
        );
        assert!(request.header("host").is_some(), "{}", case.id);
        if case.post {
            let body: Value = serde_json::from_slice(&request.body).expect("json body");
            assert_eq!(body["type"], "candleSnapshot", "{}", case.id);
            assert_eq!(body["req"]["coin"], "BTC", "{}", case.id);
            assert_eq!(body["req"]["interval"], "1m", "{}", case.id);
            assert_eq!(body["req"]["endTime"], AS_OF, "{}", case.id);
        } else {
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
        // Keep the HTTP client contract explicit: only GET and POST are ever issued.
        let _ = HttpMethod::Post;
    }
}

#[test]
fn pagination_collects_older_bars_for_paginated_venues() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for case in CASES {
        let older = shift_fixture(case.id, -10 * MINUTE);
        let (server, requests) = start_http_server(vec![
            ("200 OK".to_owned(), case.fixture.as_bytes().to_vec()),
            ("200 OK".to_owned(), older),
        ]);
        let rest = server.url("http", "");
        let adapter = adapter_with_endpoints(case.id, &rest, "ws://127.0.0.1:1");
        let series = series_for(case, Timeframe::M1);
        let updates = adapter
            .fetch_history(&client, &series, 12, Some(AS_OF), &cancel)
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        let closed = closed_bars(&updates);
        let forming: Vec<_> = updates
            .iter()
            .filter(|update| update.is_forming())
            .collect();
        let recorded = requests.lock().expect("requests");
        if case.paginates {
            assert_eq!(recorded.len(), 2, "{}", case.id);
            assert_eq!(closed.len(), 12, "{}", case.id);
            assert_eq!(forming.len(), 1, "{}", case.id);
            assert!(updates.last().expect("last").is_forming(), "{}", case.id);
            let times: Vec<i64> = closed.iter().map(|bar| bar.0).collect();
            let mut sorted = times.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                times, sorted,
                "{}: closed bars ascending and unique",
                case.id
            );
            assert_eq!(*times.last().expect("last"), T0 + 8 * MINUTE, "{}", case.id);
            let expected_first = if case.id == "okx" {
                // OKX marks the newest row of the shifted page (a historical row here) as
                // forming; fetch_history drops provisional bars outside the as-of bucket.
                T0 - 4 * MINUTE
            } else {
                T0 - 3 * MINUTE
            };
            assert_eq!(times[0], expected_first, "{}", case.id);
            if case.id != "okx" {
                for (index, time) in times.iter().enumerate() {
                    assert_eq!(
                        *time,
                        T0 - 3 * MINUTE + index as i64 * MINUTE,
                        "{}",
                        case.id
                    );
                }
            }
        } else {
            // Kraken cannot page backwards: one request, depth-capped response, no
            // silent pagination loop.
            assert_eq!(recorded.len(), 1, "{}", case.id);
            assert_eq!(closed.len(), 9, "{}", case.id);
            assert_eq!(forming.len(), 1, "{}", case.id);
            assert_eq!(closed[0].0, T0, "{}", case.id);
            assert_eq!(closed[8].0, T0 + 8 * MINUTE, "{}", case.id);
        }
        // The second request (when issued) starts from the as-of bucket minus one ms, so
        // its end parameter/time is strictly before the first page's earliest bar.
        if recorded.len() == 2 {
            let second = &recorded[1];
            let ms_marker = format!("{}", T0 - 1);
            let sec_marker = format!("{}", T0 / 1_000 - 1);
            let matched = second.query().contains(&ms_marker)
                || second.query().contains(&sec_marker)
                || (case.post && String::from_utf8_lossy(&second.body).contains("\"startTime\""));
            assert!(
                matched,
                "{}: second page cursor missing: {}",
                case.id, second.target
            );
        }
    }
}

#[test]
fn fetch_history_reports_http_status_malformed_oversize_and_network_errors() {
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let series = SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).expect("series");

    let (server, requests) =
        start_http_server(vec![("429 Too Many Requests".to_owned(), b"{}".to_vec())]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""), "ws://127.0.0.1:1");
    let error = adapter
        .fetch_history(&client, &series, 1, Some(AS_OF), &cancel)
        .expect_err("429");
    assert!(error.message().contains("HTTP status 429"), "{error}");
    assert_eq!(requests.lock().expect("requests").len(), 1);
    drop(server);

    let (server, _) = start_http_server(vec![("200 OK".to_owned(), b"not json".to_vec())]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""), "ws://127.0.0.1:1");
    let error = adapter
        .fetch_history(&client, &series, 1, Some(AS_OF), &cancel)
        .expect_err("malformed");
    assert!(error.message().contains("malformed JSON"), "{error}");
    drop(server);

    let (server, _) = start_http_server(vec![(
        "200 OK".to_owned(),
        br#"{"code":"50011","msg":"rate limit","data":[]}"#.to_vec(),
    )]);
    let okx_series = SeriesKey::new("OKX", "BTC-USDT", Timeframe::M1).expect("series");
    let adapter = adapter_with_endpoints("okx", &server.url("http", ""), "ws://127.0.0.1:1");
    let error = adapter
        .fetch_history(&client, &okx_series, 1, Some(AS_OF), &cancel)
        .expect_err("venue error");
    assert!(error.message().contains("50011"), "{error}");
    drop(server);

    // Response larger than the adapter cap is rejected by ochart-net before reading a body.
    let oversize = TestServer::start(|mut stream, _| {
        if read_http_request(&mut stream).is_some() {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                ochart_adapters::MAX_HISTORY_BODY_BYTES + 1
            );
            let _ = std::io::Write::write_all(&mut stream, head.as_bytes());
        }
    });
    let adapter = adapter_with_endpoints("binance", &oversize.url("http", ""), "ws://127.0.0.1:1");
    let error = adapter
        .fetch_history(&client, &series, 1, Some(AS_OF), &cancel)
        .expect_err("oversize");
    assert!(
        error.message().contains("history request failed"),
        "{error}"
    );
    drop(oversize);

    // Unused loopback port: connection refused is surfaced as an adapter error.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let adapter = adapter_with_endpoints(
        "binance",
        &format!("http://127.0.0.1:{port}"),
        "ws://127.0.0.1:1",
    );
    let error = adapter
        .fetch_history(&client, &series, 1, Some(AS_OF), &cancel)
        .expect_err("refused");
    assert!(
        error.message().contains("history request failed"),
        "{error}"
    );

    // A pre-cancelled token never sends a request.
    let (server, requests) = start_http_server(vec![("200 OK".to_owned(), b"[]".to_vec())]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""), "ws://127.0.0.1:1");
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let error = adapter
        .fetch_history(&client, &series, 1, Some(AS_OF), &cancelled)
        .expect_err("cancelled");
    assert!(error.message().contains("cancelled"), "{error}");
    assert!(requests.lock().expect("requests").is_empty());
    drop(server);

    // Zero limit is valid and makes no request; over-cap limits are rejected before IO.
    let (server, requests) = start_http_server(vec![("200 OK".to_owned(), b"[]".to_vec())]);
    let adapter = adapter_with_endpoints("binance", &server.url("http", ""), "ws://127.0.0.1:1");
    assert!(
        adapter
            .fetch_history(&client, &series, 0, Some(AS_OF), &cancel)
            .expect("zero limit")
            .is_empty()
    );
    let over = adapter
        .fetch_history(&client, &series, 10_001, Some(AS_OF), &cancel)
        .expect_err("over cap");
    assert!(over.message().contains("at most 10000"), "{over}");
    let kraken = adapter_for_venue("kraken").expect("kraken");
    let kraken_series = SeriesKey::new("KRAKEN", "XBTUSD", Timeframe::M1).expect("series");
    let error = kraken
        .fetch_history(&client, &kraken_series, 721, None, &cancel)
        .expect_err("kraken cap");
    assert!(error.message().contains("at most 720"), "{error}");
    let hyper = adapter_for_venue("hyperliquid").expect("hyperliquid");
    let hyper_series = SeriesKey::new("HYPERLIQUID", "BTC", Timeframe::M1).expect("series");
    let error = hyper
        .fetch_history(&client, &hyper_series, 5_001, None, &cancel)
        .expect_err("hyperliquid cap");
    assert!(error.message().contains("at most 5000"), "{error}");
    assert!(requests.lock().expect("requests").is_empty());
}

#[test]
fn deribit_daily_history_is_derived_from_hourly_candles_through_mock_http() {
    let start = T0 - 2 * DAY;
    let mut ticks = Vec::new();
    let mut open = Vec::new();
    let mut high = Vec::new();
    let mut low = Vec::new();
    let mut close = Vec::new();
    let mut volume = Vec::new();
    for index in 0..=73i64 {
        let price = 100.0 + index as f64;
        ticks.push(start + 8 * HOUR + index * HOUR);
        open.push(price);
        high.push(price + 2.0);
        low.push(price - 1.0);
        close.push(price + 1.0);
        volume.push(1.0);
    }
    let body = serde_json::to_vec(&serde_json::json!({
        "jsonrpc": "2.0",
        "result": {
            "ticks": ticks,
            "open": open,
            "high": high,
            "low": low,
            "close": close,
            "volume": volume,
            "status": "ok"
        }
    }))
    .expect("json");
    let (server, requests) = start_http_server(vec![("200 OK".to_owned(), body)]);
    let adapter = DeribitAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("adapter");
    let series = SeriesKey::new("DERIBIT", "BTC-PERPETUAL", Timeframe::D1).expect("series");
    let as_of = T0 + DAY + 10 * HOUR;
    let updates = adapter
        .fetch_history(
            &HttpClient::new(),
            &series,
            2,
            Some(as_of),
            &CancelToken::new(),
        )
        .expect("fetch daily");
    let closed = closed_bars(&updates);
    assert_eq!(closed.len(), 2);
    assert_eq!(updates.len(), 2, "derived REST history has no forming bar");
    assert_eq!(closed[0].0, T0 - DAY + 8 * HOUR);
    assert_approx(closed[0].1, 124.0);
    assert_approx(closed[0].2, 149.0);
    assert_approx(closed[0].3, 123.0);
    assert_approx(closed[0].4, 148.0);
    assert_approx(closed[0].5, 24.0);
    assert_eq!(closed[1].0, T0 + 8 * HOUR);
    assert_approx(closed[1].1, 148.0);
    assert_approx(closed[1].4, 172.0);
    assert_eq!(
        Timeframe::D1.bucket_bounds_with_session(closed[1].0, &adapter.session_calendar()),
        Some((T0 + 8 * HOUR, T0 + 8 * HOUR + DAY))
    );
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 1);
    let query = recorded[0].query();
    assert!(query.contains("resolution=60"), "{query}");
    assert!(query.contains("start_timestamp=1767088800000"), "{query}");
    assert!(query.contains(&format!("end_timestamp={as_of}")), "{query}");
}

#[test]
fn coinbase_native_h4_history_uses_four_hour_candles_through_mock_http() {
    let mut candles = Vec::new();
    for index in 0..4i64 {
        let time_secs = (T0 - 4 * HOUR + index * 4 * HOUR) / 1_000;
        let price = 100.0 + index as f64 * 4.0;
        candles.push(serde_json::json!({
            "start": time_secs.to_string(),
            "low": format!("{}", price - 1.0),
            "high": format!("{}", price + 2.0),
            "open": format!("{price}"),
            "close": format!("{}", price + 1.0),
            "volume": "1.0"
        }));
    }
    // Newest first like the real endpoint.
    candles.reverse();
    let body = serde_json::to_vec(&serde_json::json!({"candles": candles})).expect("json");
    let (server, requests) = start_http_server(vec![("200 OK".to_owned(), body)]);
    let adapter = CoinbaseAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("adapter");
    let series = SeriesKey::new("COINBASE", "BTC-USD", Timeframe::H4).expect("series");
    let as_of = T0 + 6 * HOUR + 30 * MINUTE;
    let updates = adapter
        .fetch_history(
            &HttpClient::new(),
            &series,
            2,
            Some(as_of),
            &CancelToken::new(),
        )
        .expect("fetch native h4");
    let closed = closed_bars(&updates);
    assert_eq!(closed.len(), 2);
    assert_eq!(closed.len(), 2);
    assert_eq!(
        updates.len(),
        3,
        "two closed 4h buckets plus the as-of forming bucket"
    );
    assert!(
        matches!(updates.last(), Some(BarUpdate::Forming(_, bar)) if bar.time() == T0 + 4 * HOUR)
    );
    assert_eq!(closed[0].0, T0 - 4 * HOUR);
    assert_approx(closed[0].1, 100.0);
    assert_approx(closed[0].2, 102.0);
    assert_approx(closed[0].3, 99.0);
    assert_approx(closed[0].4, 101.0);
    assert_approx(closed[0].5, 1.0);
    assert_eq!(closed[1].0, T0);
    assert_eq!(Timeframe::H4.bucket_start(closed[1].0), Some(closed[1].0));
    assert_approx(closed[1].1, 104.0);
    assert_approx(closed[1].4, 105.0);
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 1);
    let query = recorded[0].query();
    assert!(query.contains("granularity=FOUR_HOUR"), "{query}");
    assert!(query.contains("limit=3"), "{query}");
    assert!(query.contains("end=1767249000"), "{query}");
}

#[test]
fn coinbase_custom_h2_history_is_derived_from_hourly_candles_through_mock_http() {
    let start = T0 - 4 * HOUR;
    let mut candles = Vec::new();
    for index in 0..=10i64 {
        let time_secs = (start + index * HOUR) / 1_000;
        let price = 100.0 + index as f64;
        candles.push(serde_json::json!({
            "start": time_secs.to_string(),
            "low": format!("{}", price - 1.0),
            "high": format!("{}", price + 2.0),
            "open": format!("{price}"),
            "close": format!("{}", price + 1.0),
            "volume": "1.0"
        }));
    }
    candles.reverse();
    let body = serde_json::to_vec(&serde_json::json!({"candles": candles})).expect("json");
    let (server, requests) = start_http_server(vec![("200 OK".to_owned(), body)]);
    let adapter = CoinbaseAdapter::with_endpoints(&server.url("http", ""), "ws://127.0.0.1:1")
        .expect("adapter");
    let series = SeriesKey::new("COINBASE", "BTC-USD", Timeframe::Hours(2)).expect("series");
    let as_of = T0 + 6 * HOUR + 30 * MINUTE;
    let updates = adapter
        .fetch_history(
            &HttpClient::new(),
            &series,
            2,
            Some(as_of),
            &CancelToken::new(),
        )
        .expect("fetch derived h2");
    let closed = closed_bars(&updates);
    assert_eq!(closed.len(), 2);
    assert_eq!(updates.len(), 2, "complete 2h buckets only, no forming bar");
    // The derived request asks for 7 base hourly candles ending at as_of (T0+1h..T0+6h),
    // so the two complete 2h buckets open at T0+2h and T0+4h.
    assert_eq!(closed[0].0, T0 + 2 * HOUR);
    assert_approx(closed[0].1, 106.0);
    assert_approx(closed[0].5, 2.0);
    assert_eq!(closed[1].0, T0 + 4 * HOUR);
    assert_approx(closed[1].1, 108.0);
    assert_approx(closed[1].5, 2.0);
    let recorded = requests.lock().expect("requests");
    assert_eq!(recorded.len(), 1);
    let query = recorded[0].query();
    assert!(query.contains("granularity=ONE_HOUR"), "{query}");
    assert!(query.contains("limit=7"), "{query}");
    assert!(query.contains("end=1767249000"), "{query}");
    assert!(query.contains("start=1767227400"), "{query}");
}

#[test]
fn kraken_as_of_cutoff_filters_newer_rows_and_marks_the_containing_bucket_forming() {
    let case = &CASES[4];
    let (server, requests) = start_http_server(vec![(
        "200 OK".to_owned(),
        case.fixture.as_bytes().to_vec(),
    )]);
    let adapter = adapter_with_endpoints("kraken", &server.url("http", ""), "ws://127.0.0.1:1");
    let series = SeriesKey::new("KRAKEN", "XBTUSD", Timeframe::M1).expect("series");
    let as_of = T0 + 5 * MINUTE + 30_000;
    let updates = adapter
        .fetch_history(
            &HttpClient::new(),
            &series,
            12,
            Some(as_of),
            &CancelToken::new(),
        )
        .expect("kraken cutoff fetch");
    let closed = closed_bars(&updates);
    assert_eq!(closed.len(), 5);
    assert_eq!(
        closed.iter().map(|bar| bar.0).collect::<Vec<_>>(),
        vec![
            T0,
            T0 + MINUTE,
            T0 + 2 * MINUTE,
            T0 + 3 * MINUTE,
            T0 + 4 * MINUTE
        ]
    );
    assert_eq!(updates.len(), 6);
    match updates.last().expect("forming") {
        BarUpdate::Forming(_, bar) => {
            assert_eq!(bar.time(), T0 + 5 * MINUTE);
            assert_eq!(bar.open(), 105.0);
            assert_eq!(bar.close(), 105.75);
        }
        other => panic!("expected forming, got {other:?}"),
    }
    assert_eq!(requests.lock().expect("requests").len(), 1);
}
