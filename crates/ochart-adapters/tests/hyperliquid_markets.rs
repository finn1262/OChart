//! Deterministic spot + perpetual Hyperliquid adapter tests plus an opt-in live smoke test.
//!
//! Spot (`spotMeta`) and perpetual (`meta`) markets are driven against synthetic
//! provider-shaped payloads on ephemeral loopback servers. No real venue data is committed.
//!
//! Opt-in live check (must never be run in CI gates):
//!   $env:OCHART_LIVE_SMOKE="1"
//!   cargo test -p ochart-adapters --test hyperliquid_markets -- --ignored --nocapture

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{TestRequest, TestServer, read_http_request, respond, start_ws_server};
use ochart_adapters::{
    CanonicalSymbol, ContractStyle, Expiry, HyperliquidAdapter, MarketType, VenueAdapter,
    VolumeUnit,
};
use ochart_core::{BarUpdate, SeriesKey, Timeframe, TradeSide};
use ochart_net::{CancelToken, HttpClient, HttpMethod, WsMessage};
use serde_json::{Value, json};

const T0: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

fn perp_key(symbol: &str, timeframe: Timeframe) -> SeriesKey {
    SeriesKey::for_market(
        "HYPERLIQUID",
        MarketType::Perpetual,
        symbol,
        None,
        timeframe,
    )
    .expect("perp key")
}

fn spot_key(symbol: &str, timeframe: Timeframe) -> SeriesKey {
    SeriesKey::for_market("HYPERLIQUID", MarketType::Spot, symbol, None, timeframe)
        .expect("spot key")
}

fn mock_adapter(server: &TestServer) -> HyperliquidAdapter {
    HyperliquidAdapter::with_endpoints(&server.url("http", ""), &server.url("ws", ""))
        .expect("mock endpoints")
}

/// Local HTTP server routing POST /info requests by their JSON `type` field.
fn start_info_server(
    routes: Vec<(&'static str, &'static str, Vec<u8>)>,
) -> (TestServer, Arc<Mutex<Vec<TestRequest>>>) {
    let routes: Arc<Vec<(String, String, Vec<u8>)>> = Arc::new(
        routes
            .into_iter()
            .map(|(kind, status, body)| (kind.to_owned(), status.to_owned(), body))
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
        let kind = serde_json::from_slice::<Value>(&request.body)
            .ok()
            .and_then(|body| body.get("type").and_then(Value::as_str).map(str::to_owned));
        let response = kind.as_deref().and_then(|kind| {
            routes
                .iter()
                .find(|(expected, _, _)| expected == kind)
                .map(|(_, status, body)| (status.as_str(), body.as_slice()))
        });
        let (status, body) = response.unwrap_or(("404 Not Found", br#"{"error":"unknown"}"#));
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

fn meta_payload() -> Vec<u8> {
    json!({
        "universe": [
            {"name": "BTC", "isDelisted": false},
            {"name": "ETH", "isDelisted": false},
            {"name": "OLD", "isDelisted": true}
        ]
    })
    .to_string()
    .into_bytes()
}

fn spot_meta_payload() -> Vec<u8> {
    // Real spotMeta tokens are sparse: array position differs from the token's index field
    // (HYPE is token 150 at array position 3, while HYPE/USDC is pair @107).
    json!({
        "tokens": [
            {"name": "USDC", "index": 0},
            {"name": "PURR", "index": 1},
            {"name": "FILLER", "index": 7},
            {"name": "HYPE", "index": 150}
        ],
        "universe": [
            {"name": "PURR/USDC", "tokens": [1, 0], "index": 0, "isCanonical": true},
            {"name": "@107", "tokens": [150, 0], "index": 107, "isCanonical": false},
            {"name": "@999", "tokens": [999, 0], "index": 999, "isCanonical": false},
            {"name": "not a pair", "tokens": [1, 0], "index": 1, "isCanonical": false}
        ]
    })
    .to_string()
    .into_bytes()
}

fn candles_body(coin: &str) -> Vec<u8> {
    let rows = (0..3)
        .map(|index| {
            let open = 100.0 + index as f64;
            json!({
                "t": T0 + index * MINUTE,
                "T": T0 + (index + 1) * MINUTE - 1,
                "s": coin,
                "i": "1m",
                "o": format!("{open}"),
                "h": format!("{}", open + 2.0),
                "l": format!("{}", open - 1.0),
                "c": format!("{}", open + 0.5),
                "v": "1.5",
                "n": 7
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&Value::Array(rows)).expect("candles json")
}

fn candle_frame(coin: &str, time: i64, close: &str) -> String {
    json!({
        "channel": "candle",
        "data": {
            "t": time,
            "T": time + MINUTE - 1,
            "s": coin,
            "i": "1m",
            "o": "109.0",
            "c": close,
            "h": "112.0",
            "l": "107.5",
            "v": "20.0",
            "n": 7
        }
    })
    .to_string()
}

fn trade_frame(coin: &str) -> String {
    json!({
        "channel": "trades",
        "data": [{
            "coin": coin,
            "side": "B",
            "px": "109.5",
            "sz": "0.1",
            "time": T0 + 9 * MINUTE + 1_000,
            "tid": 42
        }]
    })
    .to_string()
}

fn assert_discovery_contract(adapter: &HyperliquidAdapter, symbols: &[CanonicalSymbol]) {
    assert!(!symbols.is_empty());
    let mut previous: Option<&str> = None;
    for symbol in symbols {
        assert_eq!(symbol.venue(), "HYPERLIQUID");
        if let Some(previous) = previous {
            assert!(previous < symbol.symbol(), "not sorted/deduped");
        }
        previous = Some(symbol.symbol());
        let mapped = adapter
            .canonical_symbol(symbol.symbol())
            .unwrap_or_else(|| panic!("{} does not canonicalize", symbol.symbol()));
        assert!(
            symbol.matches_canonical_identity(&mapped),
            "{} does not round-trip: {symbol:?} vs {mapped:?}",
            symbol.symbol()
        );
        for timeframe in Timeframe::ALL {
            let series = symbol
                .series_key(timeframe)
                .unwrap_or_else(|error| panic!("{}: {error}", symbol.symbol()));
            adapter.validate_series(&series).unwrap_or_else(|error| {
                panic!("{} {}: {error}", symbol.symbol(), timeframe.code())
            });
            let request = adapter
                .history_request(&series, 1, None)
                .unwrap_or_else(|error| panic!("{} history: {error}", symbol.symbol()));
            assert_eq!(request.method(), HttpMethod::Post);
        }
        let m1 = symbol.series_key(Timeframe::M1).expect("m1 series");
        let subscription = adapter.live_subscription(&m1).expect("live subscription");
        assert!(subscription.ws_url.to_string().starts_with("ws"));
    }
}

#[test]
fn canonical_instrument_separates_spot_and_perpetual_and_keeps_legacy() {
    let adapter = HyperliquidAdapter::new().expect("adapter");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");

    // Legacy spot keys resolve to the perpetual; explicit spot keys for a perp name fail.
    let legacy = adapter
        .canonical_instrument("BTC", MarketType::Spot, None)
        .expect("legacy spot key");
    assert_eq!(legacy.market_type(), MarketType::Perpetual);
    assert_eq!(legacy.contract_style(), ContractStyle::Spot);
    assert_eq!(legacy.description(), "BTC Perpetual");
    assert_eq!(legacy.volume_unit(), VolumeUnit::BaseAsset);
    assert_eq!(legacy.expiry(), None);
    assert!(
        adapter
            .validate_series(&SeriesKey::new("HYPERLIQUID", "BTC", Timeframe::M1).expect("legacy"))
            .is_ok()
    );
    assert!(
        adapter
            .validate_series(&spot_key("BTC", Timeframe::M1))
            .is_err()
    );
    assert!(
        adapter
            .validate_series(&perp_key("BTC", Timeframe::M1))
            .is_ok()
    );
    assert!(
        adapter
            .canonical_instrument("BTC", MarketType::Future, Some(expiry))
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC", MarketType::Perpetual, Some(expiry))
            .is_none()
    );

    // Canonical and @<index> spot coins resolve as Spot only.
    let purr = adapter
        .canonical_instrument("PURR/USDC", MarketType::Spot, None)
        .expect("canonical spot");
    assert_eq!(purr.market_type(), MarketType::Spot);
    assert_eq!(purr.venue_symbol(), "PURR/USDC");
    assert_eq!(purr.display_name(), "PURR/USDC");
    assert_eq!(purr.description(), "PURR / USDC");
    assert_eq!(purr.base(), "PURR");
    assert_eq!(purr.quote(), "USDC");
    assert_eq!(purr.volume_unit(), VolumeUnit::BaseAsset);
    assert!(
        adapter
            .canonical_instrument("PURR/USDC", MarketType::Perpetual, None)
            .is_none()
    );

    let indexed = adapter
        .canonical_instrument("@107", MarketType::Spot, None)
        .expect("indexed spot");
    assert_eq!(indexed.market_type(), MarketType::Spot);
    assert_eq!(indexed.symbol(), "@107");
    assert_eq!(indexed.venue_symbol(), "@107");
    assert!(
        adapter
            .canonical_instrument("@107", MarketType::Perpetual, None)
            .is_none()
    );
    assert!(
        adapter
            .canonical_instrument("BTC/USDC", MarketType::Future, Some(expiry))
            .is_none()
    );

    // Spot and perpetual series keys are distinct even when the underlying asset matches.
    let perp = perp_key("BTC", Timeframe::M1);
    let spot = spot_key("@107", Timeframe::M1);
    assert_ne!(perp, spot);
    assert!(adapter.validate_series(&spot).is_ok());
    assert_eq!(
        adapter
            .canonical_symbol("@107")
            .expect("spot")
            .series_key(Timeframe::M1)
            .expect("key"),
        spot
    );
    assert_eq!(
        adapter
            .canonical_symbol("BTC")
            .expect("perp")
            .series_key(Timeframe::M1)
            .expect("key"),
        perp
    );
}

#[test]
fn spot_meta_discovery_resolves_indexed_pair_labels_and_round_trips() {
    let adapter = HyperliquidAdapter::new().expect("adapter");
    let symbols = adapter
        .parse_spot_symbols(&spot_meta_payload())
        .expect("spotMeta");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["@107", "PURR/USDC"]
    );
    assert_discovery_contract(&adapter, &symbols);
    for symbol in &symbols {
        assert_eq!(symbol.market_type(), MarketType::Spot);
        assert_eq!(symbol.expiry(), None);
        assert_eq!(symbol.volume_unit(), VolumeUnit::BaseAsset);
        assert_eq!(symbol.contract_style(), ContractStyle::Spot);
    }
    let indexed = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "@107")
        .expect("@107");
    assert_eq!(indexed.display_name(), "HYPE/USDC");
    assert_eq!(indexed.description(), "HYPE / USDC");
    assert_eq!(indexed.base(), "HYPE");
    assert_eq!(indexed.quote(), "USDC");
    assert_eq!(indexed.venue_symbol(), "@107");
    let canonical = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "PURR/USDC")
        .expect("PURR/USDC");
    assert_eq!(canonical.description(), "PURR / USDC");
    assert_eq!(canonical.venue_symbol(), "PURR/USDC");
}

#[test]
fn spot_meta_resolves_sparse_token_indices_and_ignores_malformed_entries() {
    let adapter = HyperliquidAdapter::new().expect("adapter");
    // Synthetic sparse-index payload: positions differ from index values, duplicates keep
    // the first entry, and negative/oversized/missing/malformed indices never panic.
    let payload = json!({
        "tokens": [
            {"name": "USDC", "index": 0},
            {"name": "SPCXD", "index": 610},
            {"name": "WARS", "index": 479},
            {"name": "FIRST", "index": 48},
            {"name": "SECOND", "index": 48},
            {"name": "NEG", "index": -1},
            {"name": 123, "index": 77},
            {"name": "NOINDEX"},
            {"name": "HUGE", "index": u64::MAX}
        ],
        "universe": [
            {"name": "@465", "tokens": [610, 0], "index": 465},
            {"name": "@367", "tokens": [479, 0], "index": 367},
            {"name": "@48", "tokens": [48, 0], "index": 48},
            {"name": "@1", "tokens": [-1, 0], "index": 1},
            {"name": "@2", "tokens": [77, 0], "index": 2},
            {"name": "@3", "tokens": [42, 0], "index": 3},
            {"name": "@4", "tokens": [u64::MAX, 0], "index": 4},
            {"name": "@5", "tokens": [610], "index": 5},
            {"name": "@6", "index": 6},
            {"name": "PURR/USDC", "tokens": [1, 0], "index": 0, "isCanonical": true}
        ]
    })
    .to_string()
    .into_bytes();
    let symbols = adapter
        .parse_spot_symbols(&payload)
        .expect("sparse spotMeta");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["@367", "@465", "@48", "PURR/USDC"]
    );
    assert_discovery_contract(&adapter, &symbols);
    let description = |symbol: &str| {
        symbols
            .iter()
            .find(|candidate| candidate.symbol() == symbol)
            .expect("symbol")
            .description()
            .to_owned()
    };
    assert_eq!(description("@465"), "SPCXD / USDC");
    assert_eq!(description("@367"), "WARS / USDC");
    assert_eq!(description("@48"), "FIRST / USDC");
    assert_eq!(description("PURR/USDC"), "PURR / USDC");
}

#[test]
fn fetch_all_markets_symbols_combines_meta_and_spot_meta() {
    let (server, requests) = start_info_server(vec![
        ("meta", "200 OK", meta_payload()),
        ("spotMeta", "200 OK", spot_meta_payload()),
    ]);
    let adapter = mock_adapter(&server);
    let symbols = adapter
        .fetch_all_markets_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("all markets");
    assert_eq!(
        symbols.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["@107", "BTC", "ETH", "PURR/USDC"]
    );
    assert_eq!(
        symbols
            .iter()
            .map(|symbol| symbol.market_type())
            .collect::<Vec<_>>(),
        vec![
            MarketType::Spot,
            MarketType::Perpetual,
            MarketType::Perpetual,
            MarketType::Spot,
        ]
    );
    assert_discovery_contract(&adapter, &symbols);
    let recorded = requests.lock().expect("requests").clone();
    assert_eq!(recorded.len(), 2);
    let kinds: Vec<String> = recorded
        .iter()
        .map(|request| {
            serde_json::from_slice::<Value>(&request.body).expect("json")["type"]
                .as_str()
                .expect("type")
                .to_owned()
        })
        .collect();
    assert_eq!(kinds, vec!["meta", "spotMeta"]);
    // Default fetch_symbols remains perps-only for shared discovery compatibility.
    let perps = adapter
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("default discovery");
    assert_eq!(
        perps.iter().map(|s| s.symbol()).collect::<Vec<_>>(),
        vec!["BTC", "ETH"]
    );
}

#[test]
fn history_and_streams_route_perp_and_spot_coins_correctly() {
    let (server, _) = start_info_server(vec![
        ("meta", "200 OK", meta_payload()),
        ("spotMeta", "200 OK", spot_meta_payload()),
    ]);
    let adapter = mock_adapter(&server);
    // Populate spot pair labels the same way live discovery does.
    adapter
        .parse_spot_symbols(&spot_meta_payload())
        .expect("labels");

    for (series, coin) in [
        (perp_key("BTC", Timeframe::M1), "BTC"),
        (spot_key("@107", Timeframe::M1), "@107"),
        (spot_key("PURR/USDC", Timeframe::M1), "PURR/USDC"),
    ] {
        let request = adapter
            .history_request(&series, 3, Some(T0 + 10 * MINUTE))
            .expect("history request");
        let body: Value = serde_json::from_slice(request.body().expect("body")).expect("json");
        assert_eq!(body["type"], "candleSnapshot");
        assert_eq!(body["req"]["coin"], coin, "REST coin for {series}");
        assert_eq!(body["req"]["interval"], "1m");
        assert_eq!(body["req"]["endTime"], T0 + 10 * MINUTE);

        let updates = adapter
            .parse_history(&series, &candles_body(coin))
            .expect("parse history");
        assert_eq!(updates.len(), 3, "candles for {series}");
        for (index, update) in updates.iter().enumerate() {
            assert_eq!(update.series(), &series);
            match update {
                BarUpdate::Closed(key, bar) => {
                    assert_eq!(key, &series);
                    assert_eq!(bar.time(), T0 + index as i64 * MINUTE);
                    assert_eq!(bar.close(), 100.5 + index as f64);
                    assert_eq!(bar.volume(), 1.5);
                }
                other => panic!("expected closed, got {other:?}"),
            }
        }
        assert!(
            adapter
                .parse_history(&series, &candles_body("OTHER"))
                .is_err()
        );

        let sub = adapter.live_subscription(&series).expect("candle sub");
        let subscribe: Value = serde_json::from_str(&sub.subscribe_messages[0]).expect("json");
        assert_eq!(subscribe["subscription"]["type"], "candle");
        assert_eq!(
            subscribe["subscription"]["coin"], coin,
            "WS coin for {series}"
        );
        assert_eq!(subscribe["subscription"]["interval"], "1m");

        let first = adapter
            .handle_ws_message(&series, &candle_frame(coin, T0 + 9 * MINUTE, "109.75"))
            .expect("ws candle");
        assert_eq!(first.len(), 1);
        assert!(
            matches!(&first[0], BarUpdate::Forming(key, bar) if key == &series && bar.close() == 109.75)
        );
        assert!(
            adapter
                .handle_ws_message(&series, &candle_frame("OTHER", T0 + 9 * MINUTE, "109.75"))
                .expect("other coin")
                .is_empty()
        );

        let tick = SeriesKey::for_market(
            "HYPERLIQUID",
            series.market_type(),
            series.symbol(),
            None,
            Timeframe::Ticks(10),
        )
        .expect("tick series");
        let trade_sub = adapter.trade_subscription(&tick).expect("trade sub");
        let trade_subscribe: Value =
            serde_json::from_str(&trade_sub.subscribe_messages[0]).expect("json");
        assert_eq!(trade_subscribe["subscription"]["type"], "trades");
        assert_eq!(trade_subscribe["subscription"]["coin"], coin, "trade coin");
        let trades = adapter
            .parse_ws_trades(&tick, &trade_frame(coin))
            .expect("ws trades");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].time(), T0 + 9 * MINUTE + 1_000);
        assert_eq!(trades[0].price(), 109.5);
        assert_eq!(trades[0].quantity(), 0.1);
        assert_eq!(trades[0].side(), Some(TradeSide::Buy));
        assert_eq!(trades[0].id(), Some("42"));
        assert!(
            adapter
                .parse_ws_trades(&tick, &trade_frame("OTHER"))
                .expect("other trade coin")
                .is_empty()
        );
    }
}

#[test]
fn malformed_spot_meta_payloads_are_rejected() {
    let adapter = HyperliquidAdapter::new().expect("adapter");
    for body in [
        &b""[..],
        b"not json",
        b"{}",
        br#"{"tokens":[]}"#,
        br#"{"universe":[]}"#,
        br#"{"tokens":[],"universe":[{"name":1,"tokens":[0,0]}]}"#,
    ] {
        assert!(adapter.parse_spot_symbols(body).is_err(), "{body:?}");
    }
    // Malformed individual token or universe rows are skipped safely, not fatal.
    for body in [
        &br#"{"tokens":[{"name":1}],"universe":[]}"#[..],
        br#"{"tokens":[{"name":"USDC"}],"universe":[{"name":"@1"}]}"#,
    ] {
        assert!(
            adapter
                .parse_spot_symbols(body)
                .expect("skips malformed rows")
                .is_empty(),
            "{body:?}"
        );
    }
}

#[test]
fn mock_ws_subscribe_frames_use_spot_and_perp_coins() {
    for (coin, market_type) in [
        ("BTC", MarketType::Perpetual),
        ("@107", MarketType::Spot),
        ("PURR/USDC", MarketType::Spot),
    ] {
        let expected = json!({
            "method": "subscribe",
            "subscription": {"type": "candle", "coin": coin, "interval": "1m"}
        })
        .to_string();
        let (server, record) =
            start_ws_server(1, vec![candle_frame(coin, T0 + 9 * MINUTE, "109.75")]);
        let adapter =
            HyperliquidAdapter::with_endpoints("http://127.0.0.1:1", &server.url("ws", ""))
                .expect("ws endpoints");
        let series = SeriesKey::for_market("HYPERLIQUID", market_type, coin, None, Timeframe::M1)
            .expect("series");
        let subscription = adapter.live_subscription(&series).expect("subscription");
        let cancel = CancelToken::new();
        let mut socket = subscription
            .open(5_000, &cancel)
            .unwrap_or_else(|error| panic!("{coin}: ws connect failed: {error}"));
        let Ok(Some(WsMessage::Text(text))) = socket.read_message_timeout(Duration::from_secs(5))
        else {
            panic!("{coin}: no ws frame");
        };
        let updates = adapter.handle_ws_message(&series, &text).expect("updates");
        assert_eq!(updates.len(), 1, "{coin}");
        assert_eq!(updates[0].series(), &series);
        assert!(
            record
                .lock()
                .expect("record")
                .subscribe_frames
                .contains(&expected)
        );
        let _ = socket.close();
        drop(server);
    }
}

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() == Some("1")
}

/// Opt-in live check for BTC perpetual and both spot coin forms (`@107` and `PURR/USDC`).
/// Live REST + WS candle + WS trade assertions are required for BTC and `@107`; the quieter
/// canonical `PURR/USDC` pair checks REST history and reports idle streams honestly.
/// Prints counts and timings only - never prices, payloads or venue data files.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_hyperliquid_markets() {
    if !live_enabled() {
        println!("SKIP live_smoke_hyperliquid_markets: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let adapter = HyperliquidAdapter::new().expect("production adapter");
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let symbols = adapter
        .fetch_all_markets_symbols(&client, &cancel)
        .unwrap_or_else(|error| panic!("discovery failed: {error}"));
    let perps = symbols
        .iter()
        .filter(|symbol| symbol.market_type() == MarketType::Perpetual)
        .count();
    let spots = symbols
        .iter()
        .filter(|symbol| symbol.market_type() == MarketType::Spot)
        .count();
    assert!(
        perps > 0 && spots > 0,
        "discovery missing a market: {perps}/{spots}"
    );
    assert_discovery_contract(&adapter, &symbols);
    let indexed = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "@107")
        .expect("@107 in live spotMeta");
    assert_eq!(indexed.description(), "HYPE / USDC");
    let canonical_spot = symbols
        .iter()
        .find(|symbol| symbol.symbol() == "PURR/USDC")
        .expect("PURR/USDC in live spotMeta");
    assert_eq!(canonical_spot.description(), "PURR / USDC");
    println!("HYPERLIQUID DISCOVERY OK: perps={perps} spots={spots}");

    for (label, series, require_ws) in [
        ("perp-btc", perp_key("BTC", Timeframe::M1), true),
        ("spot-107", spot_key("@107", Timeframe::M1), true),
        ("spot-purrc", spot_key("PURR/USDC", Timeframe::M1), false),
    ] {
        let started = Instant::now();
        let updates = adapter
            .fetch_history(&client, &series, 3, None, &cancel)
            .unwrap_or_else(|error| panic!("{label}: REST history failed: {error}"));
        let closed = updates.iter().filter(|update| !update.is_forming()).count();
        let forming = updates.iter().filter(|update| update.is_forming()).count();
        assert!(closed > 0 && closed <= 3, "{label}: closed={closed}");
        for update in &updates {
            assert_eq!(update.series(), &series, "{label}: series identity");
            let time = match update {
                BarUpdate::Closed(_, bar) => bar.time(),
                BarUpdate::Forming(_, bar) => bar.time(),
            };
            assert_eq!(
                Timeframe::M1.bucket_start(time),
                Some(time),
                "{label}: M1 alignment"
            );
        }

        let candle_sub = adapter.live_subscription(&series).expect("candle sub");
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
        let deadline = Instant::now() + Duration::from_secs(if require_ws { 15 } else { 6 });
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
                Ok(Some(WsMessage::Close { .. })) => break,
                Ok(None) => continue,
                Err(error) => {
                    last_issue = Some(error.to_string());
                    break;
                }
            }
        }
        let _ = socket.close();
        cancel_ws.cancel();
        let _ = guard.join();
        if require_ws {
            assert!(
                ws_updates > 0,
                "{label}: no WS candle updates after {ws_messages} messages (issue: {last_issue:?})"
            );
        }

        let tick = SeriesKey::for_market(
            "HYPERLIQUID",
            series.market_type(),
            series.symbol(),
            None,
            Timeframe::Ticks(10),
        )
        .expect("tick series");
        let trade_sub = adapter.trade_subscription(&tick).expect("trade sub");
        let cancel_trades = CancelToken::new();
        let cancel_thread = cancel_trades.clone();
        let guard = std::thread::spawn(move || {
            for _ in 0..150 {
                if cancel_thread.is_cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel_thread.cancel();
        });
        let mut socket = trade_sub
            .open(12_000, &cancel_trades)
            .unwrap_or_else(|error| panic!("{label}: trade WS connect failed: {error}"));
        let mut trade_messages = 0usize;
        let mut live_trades = 0usize;
        let mut last_trade_issue: Option<String> = None;
        let deadline = Instant::now() + Duration::from_secs(if require_ws { 12 } else { 6 });
        while trade_messages < 200 && live_trades == 0 && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(WsMessage::Text(text))) => {
                    trade_messages += 1;
                    match adapter.parse_ws_trades(&tick, &text) {
                        Ok(trades) => live_trades += trades.len(),
                        Err(error) => last_trade_issue = Some(error.message().to_owned()),
                    }
                }
                Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) => {}
                Ok(Some(WsMessage::Close { .. })) => break,
                Ok(None) => continue,
                Err(error) => {
                    last_trade_issue = Some(error.to_string());
                    break;
                }
            }
        }
        let _ = socket.close();
        cancel_trades.cancel();
        let _ = guard.join();
        if require_ws {
            assert!(
                live_trades > 0,
                "{label}: no live trades after {trade_messages} messages (issue: {last_trade_issue:?})"
            );
        }
        println!(
            "LIVE SMOKE {} {label}: REST closed={closed} forming={forming} | WS candle messages={ws_messages} updates={ws_updates} | WS trade messages={trade_messages} trades={live_trades} elapsed_ms={}",
            if require_ws || ws_updates > 0 || live_trades > 0 {
                "OK"
            } else {
                "IDLE"
            },
            started.elapsed().as_millis()
        );
    }
}

/// Opt-in live regression: trait discovery on production endpoints must return both
/// perpetual and spot markets without recursing back into the multi-market helper.
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn production_trait_discovery_includes_perps_and_spot() {
    if std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() != Some("1") {
        return;
    }
    let adapter = HyperliquidAdapter::new().expect("production adapter");
    let via_trait: &dyn VenueAdapter = &adapter;
    let symbols = via_trait
        .fetch_symbols(&HttpClient::new(), &CancelToken::new())
        .expect("production discovery");
    let perps = symbols
        .iter()
        .filter(|s| s.market_type() == MarketType::Perpetual)
        .count();
    let spots = symbols
        .iter()
        .filter(|s| s.market_type() == MarketType::Spot)
        .count();
    assert!(perps > 0 && spots > 0, "perps={perps} spots={spots}");
    println!("PRODUCTION DISCOVERY OK perps={perps} spots={spots}");
}
