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

use std::time::Duration;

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
            Timeframe::M1.duration_ms(),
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
