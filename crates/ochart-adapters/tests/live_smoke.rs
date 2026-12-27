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

use ochart_adapters::adapter_for_venue;
use ochart_core::{BarUpdate, Timeframe};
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
