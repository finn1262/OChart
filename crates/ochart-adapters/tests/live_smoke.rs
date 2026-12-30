//! Opt-in live smoke tests for the seven wave-1 keyless venues.
//!
//! These tests are ignored by default and only run when OCHART_LIVE_SMOKE=1:
//!
//! cargo test -p ochart-adapters --test live_smoke -- --ignored --nocapture
//!
//! They perform one small REST history request (M1 and W1), validate the returned bars
//! against the OChart invariants, subscribe to the public WebSocket candle/trade stream
//! and parse at least one message. They never print prices and never write any venue data
//! to the repository.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ochart_adapters::{Expiry, MarketType, adapter_for_venue};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_net::{CancelToken, HttpClient, WsMessage};

fn live_enabled() -> bool {
    std::env::var("OCHART_LIVE_SMOKE").ok().as_deref() == Some("1")
}

fn smoke_venue(id: &str) {
    if !live_enabled() {
        println!("SKIP {id}: set OCHART_LIVE_SMOKE=1 to run opt-in live smoke tests");
        return;
    }
    let adapter = adapter_for_venue(id).unwrap_or_else(|| panic!("{id}: adapter missing"));
    let symbol = adapter
        .default_symbols()
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{id}: no default symbol"));
    let client = HttpClient::new();
    let cancel = CancelToken::new();

    let series = symbol
        .series_key(Timeframe::M1)
        .unwrap_or_else(|error| panic!("{id}: {error}"));
    let updates = adapter
        .fetch_history(&client, &series, 3, None, &cancel)
        .unwrap_or_else(|error| panic!("{id}: M1 history failed: {error}"));
    let closed: Vec<_> = updates
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some(*bar),
            BarUpdate::Forming(..) => None,
        })
        .collect();
    let forming = updates.iter().filter(|update| update.is_forming()).count();
    assert!(
        !closed.is_empty(),
        "{id}: M1 history returned no closed bars"
    );
    assert!(closed.len() <= 3, "{id}: more closed bars than requested");
    for pair in closed.windows(2) {
        assert!(
            pair[0].time() < pair[1].time(),
            "{id}: M1 closed bars are not strictly ascending"
        );
        assert_eq!(
            pair[1].time() - pair[0].time(),
            Timeframe::M1.duration_ms().expect("minute"),
            "{id}: M1 closed bars are not consecutive"
        );
    }
    for bar in &closed {
        assert_eq!(
            Timeframe::M1.bucket_start(bar.time()),
            Some(bar.time()),
            "{id}: M1 bar is not epoch-bucket aligned"
        );
    }

    let weekly_series = symbol
        .series_key(Timeframe::W1)
        .unwrap_or_else(|error| panic!("{id}: {error}"));
    let weekly = adapter
        .fetch_history(&client, &weekly_series, 2, None, &cancel)
        .unwrap_or_else(|error| panic!("{id}: W1 history failed: {error}"));
    let weekly_closed: Vec<_> = weekly
        .iter()
        .filter_map(|update| match update {
            BarUpdate::Closed(_, bar) => Some(*bar),
            BarUpdate::Forming(..) => None,
        })
        .collect();
    assert!(
        !weekly_closed.is_empty(),
        "{id}: W1 history returned no closed bars"
    );
    for bar in &weekly_closed {
        assert_eq!(
            Timeframe::W1.bucket_start(bar.time()),
            Some(bar.time()),
            "{id}: W1 bar at {} is not aligned with OChart epoch weekly buckets",
            bar.time()
        );
    }
    for pair in weekly_closed.windows(2) {
        assert!(
            pair[0].time() < pair[1].time(),
            "{id}: W1 closed bars are not strictly ascending"
        );
    }

    let subscription = adapter
        .live_subscription(&series)
        .unwrap_or_else(|error| panic!("{id}: live subscription failed: {error}"));
    let cancel_ws = CancelToken::new();
    let cancel_thread = cancel_ws.clone();
    let guard = std::thread::spawn(move || {
        for _ in 0..150 {
            if cancel_thread.is_cancelled() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        cancel_thread.cancel();
    });
    let mut socket = subscription
        .open(12_000, &cancel_ws)
        .unwrap_or_else(|error| panic!("{id}: WebSocket connect failed: {error}"));
    let mut messages = 0usize;
    let mut live_updates = 0usize;
    let mut last_issue: Option<String> = None;
    while messages < 10 && live_updates == 0 {
        match socket.read_message() {
            Ok(WsMessage::Text(text)) => {
                messages += 1;
                match adapter.handle_ws_message(&series, &text) {
                    Ok(list) => {
                        for update in &list {
                            assert_eq!(update.series(), &series, "{id}: WS update series mismatch");
                            match update {
                                BarUpdate::Closed(_, bar) => assert_eq!(
                                    Timeframe::M1.bucket_start(bar.time()),
                                    Some(bar.time()),
                                    "{id}: WS closed bar misaligned"
                                ),
                                BarUpdate::Forming(_, bar) => assert_eq!(
                                    Timeframe::M1.bucket_start(bar.time()),
                                    Some(bar.time()),
                                    "{id}: WS forming bar misaligned"
                                ),
                            }
                        }
                        live_updates += list.len();
                    }
                    Err(error) => last_issue = Some(error.to_string()),
                }
            }
            Ok(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_)) => {
                messages += 1;
            }
            Ok(WsMessage::Close { code, reason }) => {
                last_issue = Some(format!("server closed the socket: {code:?} {reason}"));
                break;
            }
            Err(error) => {
                last_issue = Some(error.to_string());
                break;
            }
        }
    }
    cancel_ws.cancel();
    let _ = guard.join();
    let _ = socket.close();
    assert!(
        live_updates > 0,
        "{id}: no WS updates after {messages} messages (last issue: {last_issue:?})"
    );
    println!(
        "LIVE SMOKE OK {id}: REST M1 closed={} forming={} | REST W1 closed={} | WS messages={} updates={}",
        closed.len(),
        forming,
        weekly_closed.len(),
        messages,
        live_updates
    );
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_binance() {
    smoke_venue("binance");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_bybit() {
    smoke_venue("bybit");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_okx() {
    smoke_venue("okx");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_coinbase() {
    smoke_venue("coinbase");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_kraken() {
    smoke_venue("kraken");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_hyperliquid() {
    smoke_venue("hyperliquid");
}

#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_smoke_deribit() {
    smoke_venue("deribit");
}

/// Opt-in live trade-feed smoke test for all seven venues: validates a 10T tick series, fetches
/// one trade-history page when the venue has a public trade-history endpoint (the others are
/// stream-only), subscribes to the trade WebSocket and parses at least one live trade. Treats
/// idle read timeouts (`Ok(None)`) as continue and waits up to 20 s per venue (bounded to 200
/// text messages). Prints counts and timings only - never prices, payloads or files.
///
/// Run with:
///   $env:OCHART_LIVE_SMOKE="1"
///   cargo test -p ochart-adapters --test live_smoke live_trade_smoke_all_venues -- --ignored --nocapture
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_trade_smoke_all_venues() {
    if !live_enabled() {
        println!("SKIP live_trade_smoke_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    for id in [
        "binance",
        "bybit",
        "okx",
        "coinbase",
        "kraken",
        "hyperliquid",
        "deribit",
    ] {
        let adapter = adapter_for_venue(id).unwrap_or_else(|| panic!("{id}: adapter missing"));
        let descriptor = adapter.descriptor();
        assert!(
            descriptor.supports_trades(),
            "{id}: descriptor declares no trade feed"
        );
        let symbol = adapter
            .default_symbols()
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{id}: no default symbol"));
        let series = symbol
            .series_key(Timeframe::Ticks(10))
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        adapter
            .validate_series(&series)
            .unwrap_or_else(|error| panic!("{id}: tick series invalid: {error}"));
        let history = if let Some(max_trades) = descriptor.trade_history().max_trades() {
            let limit = (max_trades as usize).min(50);
            let trades = adapter
                .fetch_trade_history(&client, &series, limit, None, &cancel)
                .unwrap_or_else(|error| panic!("{id}: trade history failed: {error}"));
            assert!(!trades.is_empty(), "{id}: trade history returned no trades");
            assert!(
                trades.len() <= limit,
                "{id}: trade history exceeded the requested limit"
            );
            for pair in trades.windows(2) {
                assert!(
                    pair[0].time() <= pair[1].time(),
                    "{id}: trade history is not chronological"
                );
            }
            trades.len()
        } else {
            0
        };
        let subscription = adapter
            .trade_subscription(&series)
            .unwrap_or_else(|error| panic!("{id}: trade subscription failed: {error}"));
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
        let mut socket = subscription
            .open(10_000, &cancel_ws)
            .unwrap_or_else(|error| panic!("{id}: trade WebSocket connect failed: {error}"));
        let mut messages = 0usize;
        let mut live_trades = 0usize;
        let mut last_issue = String::new();
        let live_started = Instant::now();
        let deadline = live_started + Duration::from_secs(20);
        // Idle read timeouts return Ok(None); keep reading until a trade parses, the socket
        // closes/errors, the message bound is reached, or the overall per-venue deadline passes.
        while messages < 200 && live_trades == 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
                Ok(Some(WsMessage::Text(text))) => {
                    messages += 1;
                    match adapter.parse_ws_trades(&series, &text) {
                        Ok(trades) => live_trades += trades.len(),
                        Err(error) => last_issue = error.message().to_owned(),
                    }
                }
                Ok(Some(WsMessage::Ping(_)))
                | Ok(Some(WsMessage::Pong(_)))
                | Ok(Some(WsMessage::Binary(_))) => {}
                Ok(Some(WsMessage::Close { .. })) => break,
                Ok(None) => continue,
                Err(error) => {
                    last_issue = error.to_string();
                    break;
                }
            }
        }
        let live_elapsed_ms = live_started.elapsed().as_millis();
        cancel_ws.cancel();
        let _ = socket.close();
        let _ = guard.join();
        assert!(
            live_trades > 0,
            "{id}: no live trades parsed after {messages} messages in {live_elapsed_ms} ms (last issue: {last_issue})"
        );
        println!(
            "LIVE TRADE SMOKE OK {id}: history trades={history} | WS messages={messages} live trades={live_trades} elapsed_ms={live_elapsed_ms}"
        );
    }
}

/// Opt-in live instrument-list check for all seven venues: fetches the complete tradable list,
/// verifies the discovery contract for every returned symbol (round-trip, validate every
/// timeframe, history request, live subscription), reads the venue server clock and loads a
/// few M1 candles for a non-default listed symbol. Prints counts and timings only - never
/// prices, payloads or files.
///
/// Run with:
///   $env:OCHART_LIVE_SMOKE="1"
///   cargo test -p ochart-adapters --test live_smoke live_symbol_discovery_all_venues -- --ignored --nocapture
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_symbol_discovery_all_venues() {
    if !live_enabled() {
        println!("SKIP live_symbol_discovery_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let local_now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("ms fits i64");
    let venues = [
        "binance",
        "bybit",
        "okx",
        "coinbase",
        "kraken",
        "hyperliquid",
        "deribit",
    ];
    for id in venues {
        let adapter = adapter_for_venue(id).unwrap_or_else(|| panic!("{id}: adapter missing"));
        let started = Instant::now();
        let symbols = adapter
            .fetch_symbols(&client, &cancel)
            .unwrap_or_else(|error| panic!("{id}: fetch_symbols failed: {error}"));
        let fetch_ms = started.elapsed().as_millis();
        assert!(!symbols.is_empty(), "{id}: no symbols listed");
        let mut previous: Option<&str> = None;
        for symbol in &symbols {
            if let Some(previous) = previous {
                assert!(
                    previous < symbol.symbol(),
                    "{id}: symbols are not strictly sorted/deduped: {previous} then {}",
                    symbol.symbol()
                );
            }
            previous = Some(symbol.symbol());
            let mapped = adapter
                .canonical_symbol(symbol.symbol())
                .unwrap_or_else(|| panic!("{id}: {} does not canonicalize", symbol.symbol()));
            assert_eq!(
                &mapped,
                symbol,
                "{id}: {} does not round-trip",
                symbol.symbol()
            );
            for timeframe in Timeframe::ALL {
                let series = symbol
                    .series_key(timeframe)
                    .unwrap_or_else(|error| panic!("{id}: {error}"));
                adapter.validate_series(&series).unwrap_or_else(|error| {
                    panic!("{id}: {} {} {error}", series, timeframe.code())
                });
            }
            let m1 = symbol.series_key(Timeframe::M1).expect("m1 series");
            adapter
                .history_request(&m1, 1, None)
                .unwrap_or_else(|error| {
                    panic!("{id}: {} history request: {error}", symbol.symbol())
                });
            if adapter.descriptor().supports_live() {
                let subscription = adapter.live_subscription(&m1).unwrap_or_else(|error| {
                    panic!("{id}: {} subscription: {error}", symbol.symbol())
                });
                assert!(
                    subscription.ws_url.to_string().starts_with("wss://"),
                    "{id}"
                );
            }
        }
        let defaults: Vec<String> = adapter
            .default_symbols()
            .into_iter()
            .map(|symbol| symbol.symbol().to_owned())
            .collect();
        for default in &defaults {
            assert!(
                symbols.iter().any(|symbol| symbol.symbol() == default),
                "{id}: default symbol {default} is not in the live list"
            );
        }
        let server_time = adapter
            .fetch_server_time(&client, &cancel)
            .unwrap_or_else(|error| panic!("{id}: fetch_server_time failed: {error}"));
        let skew_ms = server_time - local_now;
        assert!(
            skew_ms.abs() < 120_000,
            "{id}: server time skew {skew_ms} ms is implausible"
        );

        let preferred: &[&str] = match id {
            "binance" => &["PEPEUSDT", "DOGEUSDT", "XRPUSDT", "ADAUSDT"],
            "bybit" => &["PEPEUSDT", "DOGEUSDT", "XRPUSDT", "ADAUSDT"],
            "okx" => &["PEPE-USDT", "DOGE-USDT", "XRP-USDT", "ADA-USDT"],
            "coinbase" => &["PEPE-USD", "DOGE-USD", "XRP-USD", "ADA-USD"],
            "kraken" => &["PEPEUSD", "XDGUSD", "DOGEUSD", "XRPUSD"],
            "hyperliquid" => &["kPEPE", "WIF", "SUI", "AVAX"],
            "deribit" => &[
                "BTC_USDC-PERPETUAL",
                "ETH_USDC-PERPETUAL",
                "SOL_USDC-PERPETUAL",
                "XRP_USDC-PERPETUAL",
            ],
            _ => &[],
        };
        let non_defaults: Vec<&ochart_adapters::CanonicalSymbol> = symbols
            .iter()
            .filter(|symbol| !defaults.iter().any(|name| name == symbol.symbol()))
            .collect();
        assert!(
            !non_defaults.is_empty(),
            "{id}: live list has no non-default symbols"
        );
        let preferred_pick = preferred.iter().find_map(|name| {
            symbols
                .iter()
                .find(|symbol| symbol.symbol() == *name)
                .filter(|symbol| !defaults.iter().any(|default| default == symbol.symbol()))
        });
        let mut attempts: Vec<&ochart_adapters::CanonicalSymbol> = Vec::new();
        if let Some(pick) = preferred_pick {
            attempts.push(pick);
        }
        for candidate in &non_defaults {
            if attempts.len() >= 3 {
                break;
            }
            if !attempts
                .iter()
                .any(|existing| existing.symbol() == candidate.symbol())
            {
                attempts.push(candidate);
            }
        }
        let mut loaded = None;
        for candidate in attempts {
            let series = candidate.series_key(Timeframe::M1).expect("series");
            match adapter.fetch_history(&client, &series, 3, None, &cancel) {
                Ok(updates) => {
                    let closed = updates.iter().filter(|update| !update.is_forming()).count();
                    if closed > 0 {
                        loaded = Some((candidate.symbol().to_owned(), closed, updates.len()));
                        break;
                    }
                }
                Err(_) => continue,
            }
        }
        let (loaded_symbol, closed, total_updates) = loaded
            .unwrap_or_else(|| panic!("{id}: no non-default listed symbol loaded M1 candles"));
        println!(
            "LIVE SYMBOLS OK {id}: listed={} defaults={} fetch_ms={fetch_ms} server_time_ms={server_time} skew_ms={skew_ms} non_default={loaded_symbol} closed={closed} updates={total_updates}",
            symbols.len(),
            defaults.len()
        );
    }
}

/// One cell of the #96 source x market-type matrix (spot, perpetual, dated futures).
struct MatrixCell {
    venue: &'static str,
    label: &'static str,
    input: &'static str,
    market_type: MarketType,
    expiry: Option<&'static str>,
    /// Whether a trade-driven candle frame is expected within the bounded live window.
    /// Illiquid dated contracts and Coinbase-routed Deribit spot may stay idle while the
    /// subscription itself is still verified.
    require_ws: bool,
    idle_note: &'static str,
}

impl MatrixCell {
    fn spot(
        venue: &'static str,
        input: &'static str,
        require_ws: bool,
        idle_note: &'static str,
    ) -> Self {
        Self {
            venue,
            label: "spot",
            input,
            market_type: MarketType::Spot,
            expiry: None,
            require_ws,
            idle_note,
        }
    }

    fn perp(venue: &'static str, input: &'static str, require_ws: bool) -> Self {
        Self {
            venue,
            label: "perp",
            input,
            market_type: MarketType::Perpetual,
            expiry: None,
            require_ws,
            idle_note: "",
        }
    }

    fn future(
        venue: &'static str,
        input: &'static str,
        expiry: &'static str,
        require_ws: bool,
        idle_note: &'static str,
    ) -> Self {
        Self {
            venue,
            label: "future",
            input,
            market_type: MarketType::Future,
            expiry: Some(expiry),
            require_ws,
            idle_note,
        }
    }
}

/// All working cells of the #96 source x market-type matrix. Dated contract identifiers
/// are current as of the 2026-12-30/31 docs check and are validated through
/// VenueAdapter::canonical_instrument (never through hardcoded venue REST paths).
fn matrix_cells() -> Vec<MatrixCell> {
    vec![
        MatrixCell::spot("binance", "BTCUSDT", true, ""),
        MatrixCell::perp("binance", "BTCUSDT", true),
        MatrixCell::future(
            "binance",
            "BTCUSDT_270326",
            "2027-03-26",
            false,
            "thinly traded dated contract",
        ),
        MatrixCell::spot("bybit", "BTCUSDT", true, ""),
        MatrixCell::perp("bybit", "BTCUSDT", true),
        MatrixCell::future(
            "bybit",
            "BTCUSDT-26MAR27",
            "2027-03-26",
            false,
            "thinly traded dated contract",
        ),
        MatrixCell::spot("okx", "BTC-USDT", true, ""),
        MatrixCell::perp("okx", "BTC-USDT-SWAP", true),
        MatrixCell::future(
            "okx",
            "BTC-USD-270129",
            "2027-01-29",
            false,
            "thinly traded dated contract",
        ),
        MatrixCell::spot("coinbase", "BTC-USD", true, ""),
        MatrixCell::perp("coinbase", "BIP-20DEC30-CDE", true),
        MatrixCell::future(
            "coinbase",
            "BIT-29JAN27-CDE",
            "2027-01-29",
            false,
            "thinly traded dated CFM contract",
        ),
        MatrixCell::spot("kraken", "XBTUSD", true, ""),
        MatrixCell::perp("kraken", "PF_XBTUSD", true),
        MatrixCell::future(
            "kraken",
            "FF_XBTUSD_270326",
            "2027-03-26",
            false,
            "thinly traded flexible future",
        ),
        MatrixCell::spot("hyperliquid", "@107", true, ""),
        MatrixCell::perp("hyperliquid", "BTC", true),
        MatrixCell::spot(
            "deribit",
            "BTC_USDC",
            false,
            "Coinbase-routed Deribit spot emits no Deribit chart.trades candle frames",
        ),
        MatrixCell::perp("deribit", "BTC-PERPETUAL", true),
        MatrixCell::future("deribit", "BTC-1JAN27", "2027-01-01", true, ""),
    ]
}

struct MatrixCounts {
    m1_closed: usize,
    m1_forming: usize,
    w1_closed: usize,
    ws_messages: usize,
    ws_updates: usize,
    elapsed_ms: u128,
}

fn verify_matrix_cell(
    cell: &MatrixCell,
    client: &HttpClient,
    cancel: &CancelToken,
) -> MatrixCounts {
    let started = Instant::now();
    let id = format!("{} {}", cell.venue, cell.label);
    let adapter = adapter_for_venue(cell.venue).unwrap_or_else(|| panic!("{id}: adapter missing"));
    let expiry = cell
        .expiry
        .map(|date| Expiry::parse(date).unwrap_or_else(|error| panic!("{id}: {error}")));
    let canonical = adapter
        .canonical_instrument(cell.input, cell.market_type, expiry)
        .unwrap_or_else(|| {
            panic!(
                "{id}: canonical_instrument({}) returned None - full market support required",
                cell.input
            )
        });
    assert_eq!(
        canonical.market_type(),
        cell.market_type,
        "{id}: canonical market type mismatch"
    );
    assert_eq!(
        canonical.expiry(),
        expiry,
        "{id}: canonical expiry mismatch"
    );
    let series = SeriesKey::for_market(
        adapter.descriptor().venue_code(),
        cell.market_type,
        canonical.symbol(),
        canonical.expiry(),
        Timeframe::M1,
    )
    .unwrap_or_else(|error| panic!("{id}: full-identity series key failed: {error}"));
    assert_eq!(
        series,
        canonical
            .series_key(Timeframe::M1)
            .unwrap_or_else(|error| panic!("{id}: canonical series key failed: {error}")),
        "{id}: canonical symbol and SeriesKey disagree"
    );
    adapter
        .validate_series(&series)
        .unwrap_or_else(|error| panic!("{id} {series}: series validation failed: {error}"));

    let updates = adapter
        .fetch_history(client, &series, 3, None, cancel)
        .unwrap_or_else(|error| panic!("{id} {series}: REST M1 failed: {error}"));
    let mut m1_closed = 0usize;
    let mut m1_forming = 0usize;
    for update in &updates {
        assert_eq!(
            update.series(),
            &series,
            "{id} {series}: M1 update identity"
        );
        let time = match update {
            BarUpdate::Closed(_, bar) => {
                m1_closed += 1;
                bar.time()
            }
            BarUpdate::Forming(_, bar) => {
                m1_forming += 1;
                bar.time()
            }
        };
        assert_eq!(
            Timeframe::M1.bucket_start(time),
            Some(time),
            "{id} {series}: M1 bar misaligned"
        );
    }
    assert!(
        m1_closed > 0 && m1_closed <= 3,
        "{id} {series}: closed M1={m1_closed}"
    );

    let weekly_series = SeriesKey::for_market(
        adapter.descriptor().venue_code(),
        cell.market_type,
        canonical.symbol(),
        canonical.expiry(),
        Timeframe::W1,
    )
    .unwrap_or_else(|error| panic!("{id}: W1 series key failed: {error}"));
    let weekly = adapter
        .fetch_history(client, &weekly_series, 2, None, cancel)
        .unwrap_or_else(|error| panic!("{id} {weekly_series}: REST W1 failed: {error}"));
    let mut w1_closed = 0usize;
    for update in &weekly {
        assert_eq!(
            update.series(),
            &weekly_series,
            "{id} {weekly_series}: W1 update identity"
        );
        if let BarUpdate::Closed(_, bar) = update {
            w1_closed += 1;
            assert_eq!(
                Timeframe::W1.bucket_start(bar.time()),
                Some(bar.time()),
                "{id} {weekly_series}: W1 bar misaligned"
            );
        }
    }
    assert!(w1_closed > 0, "{id} {weekly_series}: no closed W1 bars");

    let subscription = adapter
        .live_subscription(&series)
        .unwrap_or_else(|error| panic!("{id} {series}: live subscription failed: {error}"));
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
    let mut socket = subscription
        .open(12_000, &cancel_ws)
        .unwrap_or_else(|error| panic!("{id} {series}: WS connect failed: {error}"));
    let mut ws_messages = 0usize;
    let mut ws_updates = 0usize;
    let last_issue: Option<String> = None;
    let deadline = Instant::now() + Duration::from_secs(if cell.require_ws { 14 } else { 4 });
    let msg_cap = if cell.require_ws { 24 } else { 8 };
    while ws_messages < msg_cap && ws_updates == 0 && Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match socket.read_message_timeout(remaining.min(Duration::from_millis(500))) {
            Ok(Some(WsMessage::Text(text))) => {
                ws_messages += 1;
                match adapter.handle_ws_message(&series, &text) {
                    Ok(list) => {
                        for update in &list {
                            assert_eq!(update.series(), &series, "{id} {series}: WS identity");
                            let time = match update {
                                BarUpdate::Closed(_, bar) => bar.time(),
                                BarUpdate::Forming(_, bar) => bar.time(),
                            };
                            assert_eq!(
                                Timeframe::M1.bucket_start(time),
                                Some(time),
                                "{id} {series}: WS candle misaligned"
                            );
                        }
                        ws_updates += list.len();
                    }
                    Err(error) => {
                        let issue = format!("WS parse failed: {}", error.message());
                        cancel_ws.cancel();
                        let _ = socket.close();
                        let _ = guard.join();
                        panic!("{id} {series}: {issue}");
                    }
                }
            }
            Ok(Some(WsMessage::Ping(_) | WsMessage::Pong(_) | WsMessage::Binary(_))) => {}
            Ok(Some(WsMessage::Close { code, reason })) => {
                let issue = format!("server closed the socket: {code:?} {reason}");
                cancel_ws.cancel();
                let _ = socket.close();
                let _ = guard.join();
                panic!("{id} {series}: {issue}");
            }
            // Idle read timeout: no candle frame yet, but the socket is healthy.
            Ok(None) => {}
            Err(error) => {
                let issue = format!("WS read failed: {error}");
                cancel_ws.cancel();
                let _ = socket.close();
                let _ = guard.join();
                panic!("{id} {series}: {issue}");
            }
        }
    }
    cancel_ws.cancel();
    let _ = socket.close();
    let _ = guard.join();
    assert!(
        !cell.require_ws || ws_updates > 0,
        "{id} {series}: no WS candle updates after {ws_messages} messages (last issue: {last_issue:?})"
    );
    if ws_updates == 0 {
        println!(
            "LIVE MATRIX IDLE {id} {series}: ws_messages={ws_messages} note={} last_issue={last_issue:?}",
            cell.idle_note
        );
    }
    MatrixCounts {
        m1_closed,
        m1_forming,
        w1_closed,
        ws_messages,
        ws_updates,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

/// Opt-in comprehensive live verification matrix for every working cell of the #96
/// source x market-type table (spot, perpetual, dated futures). Each cell resolves a
/// full-identity SeriesKey through canonical_instrument, validates REST M1/W1 history
/// and opens the live WebSocket candle stream. Counts and timings only - never prices,
/// payloads or written venue data.
///
/// Run with:
///   $env:OCHART_LIVE_SMOKE="1"
///   cargo test -p ochart-adapters --test live_smoke live_market_matrix_all_venues -- --ignored --nocapture
#[test]
#[ignore = "opt-in live network smoke test; set OCHART_LIVE_SMOKE=1 and run with --ignored"]
fn live_market_matrix_all_venues() {
    if !live_enabled() {
        println!("SKIP live_market_matrix_all_venues: set OCHART_LIVE_SMOKE=1");
        return;
    }
    let client = HttpClient::new();
    let cancel = CancelToken::new();
    let started = Instant::now();
    let cells = matrix_cells();
    assert_eq!(cells.len(), 20, "expected 20 working #96 matrix cells");
    let mut verified = 0usize;
    let pending = 0usize;
    let mut idle = 0usize;

    for cell in cells {
        let counts = verify_matrix_cell(&cell, &client, &cancel);
        verified += 1;
        if counts.ws_updates == 0 {
            idle += 1;
        }
        println!(
            "LIVE MATRIX OK {} {} ({}): rest_m1_closed={} rest_m1_forming={} rest_w1_closed={} ws_messages={} ws_updates={} elapsed_ms={}",
            cell.venue,
            cell.label,
            cell.input,
            counts.m1_closed,
            counts.m1_forming,
            counts.w1_closed,
            counts.ws_messages,
            counts.ws_updates,
            counts.elapsed_ms
        );
    }

    // Hyperliquid offers no dated futures: explicit Future identity must be rejected.
    let hyperliquid = adapter_for_venue("hyperliquid").expect("hyperliquid adapter");
    let expiry = Expiry::parse("2027-03-26").expect("expiry");
    assert!(
        hyperliquid
            .canonical_instrument("BTC", MarketType::Future, Some(expiry))
            .is_none(),
        "hyperliquid: dated futures must not be offered"
    );
    assert!(
        pending == 0 && verified == 20,
        "expected all 20 working #96 cells verified with none pending, got verified={verified} pending={pending}"
    );
    println!(
        "LIVE MATRIX COMPLETE: verified={verified} pending={pending} idle_ws={idle} not_offered=1 (hyperliquid future) elapsed_ms={}",
        started.elapsed().as_millis()
    );
}
